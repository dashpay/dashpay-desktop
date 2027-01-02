//! Platform addresses behind the facade calls of `platform_addresses.rs`
//! (release 0.1, lane E2; m4 §2.12): the balance as the sync loop left it,
//! the activity rows, and "Move to Dash wallet". Not part of the facade.
//!
//! **Reads.** Every decision (the activity, a move's settlement, its plan
//! and nonces) rests on one proved read of the payment account's addresses
//! (`MoveNet::read`, `AddressInfo::fetch_many_with_metadata`): their nonces,
//! balances and the proof's block height. A move's read passes rule 5 as the
//! identity withdrawal does (DP3-04): once the fallback latch is set and
//! the mode enforces, it is repeated until its proofs used only SPV-verified
//! quorum keys (`trust::scoped`), within the gate's wait, else the move is
//! refused before anything is redeemed. The activity takes one read and,
//! unverified, decides nothing. Drive answers for at most
//! [`MAX_READ_ADDRESSES`] at once, so a read of more is made of several
//! requests and accepted only once all of them are proved at one height
//! ([`read_at_one_height`]): the balances and nonces of one block, as a
//! single request's are.
//!
//! **Activity.** platform-wallet keeps balances, not transfers. Each read
//! compares the proved balances with the baseline the last read stored, at
//! its proof height (a read older than the baseline decides nothing; on a
//! test network that was [`started_over`] it is the new baseline, and the moves
//! done before it no longer say which nonces are used), and records a row for
//! each address whose balance rose (`incoming`) or fell (`outgoing`). On a
//! restored/imported wallet (neither `created_here` nor `generated_here`),
//! the first read without a baseline seeds the current balances silently
//! without emitting `incoming` rows, so pre-existing balances are never
//! stamped with the sync time (deferring while a funded address is held).
//! A wallet whose phrase was made on this device records balances found
//! on its first read as incoming.
//! The rows, the moves the read settled and the new baseline are written in
//! one durable transaction. A move's own spend is no `outgoing` row: while
//! it is pending its inputs are not compared, and once it is done the first
//! fall of each input, up to what the move took from it (and the fee, on
//! the fee source), is the move's. What came to an input since the baseline,
//! before or after the move, is `incoming` once the address is compared, the
//! move's fall added back to what is left ([`Fall`]). An "Add from Dash wallet" (0.2,
//! `platform_fund.rs`) is no `incoming` row either: while its apply runs
//! its address is not compared, and once the apply is proved the first rise
//! of the address, up to what the fund added, is the fund's (its own
//! `from_core` row); a first rise by less waits for a read that shows all of
//! it ([`PROOF_WAIT_SECS`]). Before that, a rise of its address up to the lock's
//! credits is read as the fund's (`absorbed`, so the fund done takes only
//! the rest) only once the fund is *armed*: recorded durably just before an
//! apply asks for the lock key's signature ([`Arming`]), and undone if that
//! apply released none. A fund
//! still waiting for its proof, refused before its signature, or never
//! tried absorbs nothing. A restored lock (no fund step of this install
//! signed it) has no record until its apply is armed.
//!
//! A pending fund ends on the lock's evidence, read by its exact outpoint
//! (`unfinished_funds::fund_evidence`), never by a second lock or apply:
//! the library's proved `Consumed` (live, or stored for a lock a reload no
//! longer loads) or a settled record completes it with
//! its estimate, marked `estimated`; Platform's unproved "already consumed"
//! (kept as a record of its own) completes an own fund only once an apply
//! of it released a signature, else closes it (`failed`), and removes a
//! restored lock's record (only a proved apply completes one: no row, no
//! allowance), a record closed or removed giving what it absorbed back as
//! `incoming`; and a lock the library no
//! longer tracks once SPV and the scan caught up closes a recover or an unarmed fund (a
//! lock swept by a conflicting transaction, or untracked as never sent:
//! platform-wallet's `sync/reconstruction.rs` and `sync/tracking.rs`). An
//! armed fund whose lock is neither tracked nor stored `Consumed` stays
//! pending. The hold is taken under the
//! read's lock ([`hold_fund`]), so a read ran wholly before it or sees it.

//! **Moves.** A move withdraws to the quote's address, one of the wallet's
//! Core receiving addresses. Its inputs, the nonces it signs at (proved + 1)
//! and the credits it takes are fixed first, and recorded `pending` durably
//! (and read back) before the permit's signer can sign anything; it signs at
//! those nonces (`ExplicitWithNonces`), and Drive takes an input only at its
//! stored nonce + 1, so of two transitions at one input's nonce at most one
//! executes. A move is `done` only once a proved read shows every input at
//! or past its signed nonce (the library's answer is a snapshot of the
//! addresses, not proof of this transition); `failed` when it can never
//! execute (not every input was signed), or when a proof at a height above
//! the first read after its call still shows its nonces unused. A node's
//! error to a signed move, a consensus error too, settles nothing: it is one
//! node's answer, not proof. Nothing else ages a move out: an unknown
//! one stays `pending` and refuses the next move (`credits.move_pending`).
//! A move `failed` by height may still execute (its transition stays valid
//! while its nonces are unused), so a later move must sign exactly its
//! inputs at its nonces, or is refused the same way; when either pays a
//! Platform address it must also have its exact terms (the held send's
//! exact retry, re-signed on its stored terms), and a retry of a send that
//! landed pays nothing (m4 §2.12).
//!
//! **Restarts.** The record is stored able to land before anything is
//! signed, and only a definitive refusal clears that; every `pending`
//! record read back is treated so (one stored by an earlier build too).
//! So a move whose process stopped anywhere after the record, or whose
//! outcome write failed, is settled by the next reads exactly as a live
//! one: the first records its height, its nonces reached make it `done`,
//! a higher proof of them unused makes it `failed` and holding.
//!
//! **Groups.** When the nonces of moves sharing inputs and nonces are
//! taken, one proof settles all of them. With equal terms (the amounts,
//! the fee estimate, the payout and the address) the history is the same
//! whichever executed: the newest member the library answered is `done`,
//! else the oldest, the others `failed`. With other terms nothing says
//! which executed (the library's answer is a snapshot, rs-sdk
//! `broadcast.rs:70-77`): the newest is `done` for the group, with the
//! inputs' proved debit and no payout or fee attributed, and the others
//! `replaced`. 0.1 assumes one device per wallet.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use dash_sdk::platform::FetchMany;
use dash_sdk::query_types::AddressInfo;
use dashcore::OutPoint;
use dpp::address_funds::{AddressFundsFeeStrategy, AddressFundsFeeStrategyStep, PlatformAddress};
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::dashcore::Network;
use dpp::identity::Identity;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::core_script::CoreScript;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::state_transition::StateTransition;
use dpp::version::PlatformVersion;
use futures_util::future::try_join_all;
use key_wallet::PlatformP2PKHAddress;
use key_wallet::bip32::DerivationPath;
use platform_wallet::error::promote_address_nonce_error_or_sdk;
use platform_wallet::{PlatformWallet, PlatformWalletError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::address_transitions::{self, Placeholder, Spend};
use super::credit_costs::{self, address_withdrawal_metered_bound};
use super::credits::{TopUpFromPlatformOutcome, TopUpFromPlatformQuote, WithdrawAmount};
use super::errors::{CreditsError, PlatformError};
use super::flows::{FlowKind, GrantRequest, PendingDispatch};
use super::identity_writes::identity_locks;
use super::input0::{self, Input0Refused, Input0Rules};
use super::money_gate::{Refusal, Subject};
use super::names::{NameAuthority, check_credit_cap};
use super::platform_addresses::{
    MoveToCoreOutcome, MoveToCoreQuote, PlatformActivity, PlatformActivityKind,
    PlatformActivityState, PlatformAddressBalance, PlatformAddressRow, PlatformCancelQuote,
    PlatformReceiveAddress, PlatformSendOutcome, PlatformSendQuote, PlatformShieldOutcome,
    PlatformShieldQuote, RecipientProblem, TopUpIntent,
};
use super::registration_flow::parse_identity;
use super::requests::{leased, write_permit};
use super::shielded::move_progress::while_checked;
use super::shielded_pool;
use super::signers::{VaultIdentitySigner, VaultPlatformAddressSigner};
use super::trust::{self, Rule5};
use super::withdrawal;
use crate::events::unix_now;
use crate::session::Manager;
use crate::{NetworkSession, PlatformChange, WalletId};

/// The Platform payment account the wallet's addresses live in.
const ACCOUNT: u32 = 0;
/// The change rows kept, the newest.
const ROWS_KEPT: usize = 200;
/// How long `sync_platform_addresses` waits for a pass already running.
const PASS_WAIT: Duration = Duration::from_secs(120);

/// Before the baseline had a height (never shipped; read once, then gone).
const LEGACY_SNAPSHOT_KEY: &str = "platform_address/snapshot";
const BASELINE_KEY: &str = "platform_address/baseline";
const ROW_PREFIX: &str = "platform_address/row/";
pub(super) const MOVE_PREFIX: &str = "platform_address/move/";
const FUND_PREFIX: &str = "platform_address/fund/";
const FROM_SHIELDED_PREFIX: &str = "platform_address/from_shielded/";

/// What a move pays: the wallet's Core address, or a Platform address.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MoveKind {
    /// "Move to Dash wallet" (an address credit withdrawal); every 0.1
    /// record.
    #[default]
    ToCore,
    /// A send to a Platform address (an address funds transfer, 0.2).
    Transfer,
    /// A payment to a DashPay contact's Core address (an address credit
    /// withdrawal, C-funding P4), built only by `contact_pay`.
    ToContact,
    /// A top-up of one of the wallet's identities (1.0 C3a, an identity
    /// top-up from addresses): `to` is the identity (base58), the fee comes
    /// from input 0 and the claims are what the identity gains.
    ToIdentity,
    /// A registration's identity create from addresses (1.0 C4a, C-funding
    /// F9): `to` is the identity its inputs and nonces give (base58), the
    /// record's id names the registration's draft. Held and exited as a
    /// top-up is: nonces taken with no exit document settle it.
    Register,
    /// A shield of the claims into the wallet's own shielded account (a
    /// Shield transition, C-routes C1a): `to` is the account's payment
    /// address, the fee comes from input 0 and the claims are the note's
    /// value. Held and exited as a top-up is.
    ToShielded,
}

impl MoveKind {
    /// Executed, it leaves only its nonces taken, so beside its exit at
    /// its key it holds until a document says which executed: a top-up, a
    /// registration's create or a shield (C-routes C3-9, C1-7).
    pub(crate) fn held_as_top_up(self) -> bool {
        matches!(
            self,
            MoveKind::ToIdentity | MoveKind::Register | MoveKind::ToShielded
        )
    }

    /// Executed, it leaves a withdrawal document whose id its inputs, nonces
    /// and payout give: a move to Core or a contact payout.
    pub(crate) fn withdraws(self) -> bool {
        matches!(self, MoveKind::ToCore | MoveKind::ToContact)
    }

    /// Executed, it leaves nothing but its nonces taken: beside a held one
    /// only a withdrawal's document says which of a key's moves executed
    /// (C-routes C3-9, #762).
    fn leaves_no_document(self) -> bool {
        self.held_as_top_up() || self == MoveKind::Transfer
    }
}

/// One move as recorded before it is signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MoveRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tip: Option<super::TipBinding>,
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) kind: MoveKind,
    pub(crate) inputs: Vec<MoveInput>,
    /// What the addresses may lose: the amount and the fee the plan keeps
    /// for it (a withdrawal's estimate, a transfer's band), or, when the
    /// output pays the fee, the amount alone.
    pub(crate) credits: u64,
    /// The fee estimate (dpp's minimum fee for the transition; no cap
    /// exists).
    pub(crate) fee_credits: u64,
    /// A withdrawal's payout on Core; 0 for a transfer.
    pub(crate) expected_duffs: u64,
    /// The Core address (a withdrawal), the bech32m Platform address (a
    /// transfer) or the identity (base58, a top-up) it pays.
    pub(crate) to: String,
    /// A transfer whose one output pays the fee (`ReduceOutput`, Max): its
    /// inputs give exactly their amounts and the recipient receives the
    /// output less the fee.
    #[serde(default)]
    pub(crate) fee_from_output: bool,
    pub(crate) at: u64,
    pub(crate) state: PlatformActivityState,
    /// A signature was released.
    #[serde(default)]
    pub(crate) signed: bool,
    /// The library's call returned `Ok` (no proof of execution), or, once it is
    /// done, its inputs fell by just what it gives.
    #[serde(default)]
    pub(crate) answered: bool,
    /// Its transition may still execute: signed, and nothing shows it never
    /// can. Such a move holds its inputs' nonces until they are taken.
    #[serde(default)]
    pub(crate) can_land: bool,
    /// The proof height of the first read after its call returned.
    #[serde(default)]
    pub(crate) seen_at: Option<u64>,
    /// Settled in a group whose proof does not say which member executed:
    /// one of them did, and the history can't name it.
    #[serde(default)]
    pub(crate) unattributed: bool,
    /// Done: the fee the proved balances show it took.
    #[serde(default)]
    pub(crate) fee_taken: Option<u64>,
    /// Done for a group of moves with other terms at its inputs and nonces
    /// (module doc, Moves): what the group took, unattributed.
    #[serde(default)]
    pub(crate) group: Option<GroupOutcome>,
    /// The protocol version it was signed at (`None` before 0.2).
    #[serde(default)]
    pub(crate) version: Option<u32>,
    /// The outcome rule it was written under: [`HOLD_RULE`], or 0 for a
    /// record from before it, which a node's consensus error to its signed
    /// transition may have marked unable to land (#471). [`FALL_RULE`] once
    /// this build settled it done.
    #[serde(default)]
    pub(crate) rule: u8,
    /// The held withdrawal or contact payout this transfer cancels (#762):
    /// at its inputs and nonces, to one of the wallet's own Platform
    /// addresses, so it pays no one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cancel_of: Option<String>,
    /// The held send or cancel this move to Core is the way out of (#762,
    /// #1006).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exit_of: Option<String>,
    /// A way out whose link fields disagree with its id: it stays a contact
    /// payout with no link, settled only on a withdrawal's document.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) link_conflict: bool,
}

/// What a way out of a held record is (#762).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    /// The "Move to Dash wallet" of a held send.
    Exit,
    /// The cancel of a held withdrawal or payout.
    Cancel,
}

/// A way out's id: its link and the record it is the way out of, which a
/// build that drops the fields it does not know keeps (C D1 H1). No other
/// id starts so.
fn way_out_id(link: Link, of: &str, at: &str) -> String {
    match link {
        Link::Exit => format!("exit-of-{of}-at-{at}"),
        Link::Cancel => format!("cancel-of-{of}-at-{at}"),
    }
}

/// The link and the record a way out's `id` names.
pub(crate) fn way_out_of(id: &str) -> Option<(Link, &str)> {
    let (link, rest) = match id.strip_prefix("exit-of-") {
        Some(rest) => (Link::Exit, rest),
        None => (Link::Cancel, id.strip_prefix("cancel-of-")?),
    };
    let (of, _) = rest.rsplit_once("-at-")?;
    (!of.is_empty()).then_some((link, of))
}

impl MoveRecord {
    /// A way out of a held send or payout (#762): stored as a contact
    /// payout, so a build before it settles the pair only on a withdrawal's
    /// document and otherwise holds it.
    fn way_out(&self) -> bool {
        self.cancel_of.is_some() || self.exit_of.is_some() || self.link_conflict
    }

    /// Its kind and link back from the stored form: from the fields, or
    /// from the id once a build before #762 dropped them. Fields that
    /// disagree with the id leave it a linkless contact payout.
    fn restore_link(&mut self) {
        let named = way_out_of(&self.id).map(|(link, of)| (link, of.to_owned()));
        let fields = match (self.exit_of.take(), self.cancel_of.take()) {
            (None, None) => None,
            (Some(of), None) => Some((Link::Exit, of)),
            (None, Some(of)) => Some((Link::Cancel, of)),
            (Some(_), Some(_)) => {
                self.link_conflict = true;
                None
            }
        };
        let agree = fields.is_none() || fields == named;
        match named {
            Some((link, of)) if agree && !self.link_conflict => {
                self.kind = match link {
                    Link::Exit => MoveKind::ToCore,
                    Link::Cancel => MoveKind::Transfer,
                };
                match link {
                    Link::Exit => self.exit_of = Some(of),
                    Link::Cancel => self.cancel_of = Some(of),
                }
            }
            None if fields.is_none() && !self.link_conflict => {}
            _ => {
                self.link_conflict = true;
                self.kind = MoveKind::ToContact;
            }
        }
    }

    /// A contact payout's record: never a way out stored as one.
    pub(crate) fn pays_contact(&self) -> bool {
        self.kind == MoveKind::ToContact && !self.link_conflict
    }
}

/// Records written since #471: no error after a signature settles one.
pub(crate) const HOLD_RULE: u8 = 1;

/// Records this build settled done, with each input's balance before: their
/// fall is added back to a listed address ([`Fall`]) and spent once the address
/// is compared. An earlier build kept the fall of a move it had read unless it
/// saw the address fall: added back, it would be a payment no one made. So
/// those not read when it read last are [`HOLD_RULE`]'s again
/// ([`Baseline::falls_read`]).
pub(crate) const FALL_RULE: u8 = 2;

/// [`MoveRecord::terms`]: the kind and fee rule, the inputs (address,
/// nonce, credits), the fee estimate, the payout and the destination.
type Terms<'a> = (
    (MoveKind, bool),
    Vec<(&'a str, u32, u64)>,
    u64,
    u64,
    &'a str,
);

/// A group's `Done` (module doc, Moves): the proved debit of its inputs
/// (`None` when a balance before is not on record) and the destination,
/// when every member named the same one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GroupOutcome {
    pub(crate) debit: Option<u64>,
    pub(crate) to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MoveInput {
    /// bech32m.
    pub(crate) address: String,
    /// The nonce the transition signs at (Platform's stored one + 1).
    pub(crate) nonce: u32,
    /// What the move withdraws from it.
    pub(crate) credits: u64,
    /// Its proved balance when the move was planned; 0 when that is not known, as
    /// no move is planned on nothing.
    #[serde(default)]
    pub(crate) before: u64,
    /// The fee is deducted from it.
    #[serde(default)]
    pub(crate) fee_source: bool,
    /// Once the move is done: the fall of the address's balance still to
    /// be read as the move's (module doc), 0 once read.
    #[serde(default)]
    pub(crate) unseen: u64,
}

/// One proved read: bech32m → `(nonce, credits)` (`None`: Platform holds no
/// such address), at the proof's block height.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) height: u64,
    pub(crate) at: BTreeMap<String, Option<(u32, u64)>>,
    /// Verified as a payment to a contact needs it ([`payouts_gated`]).
    pub(crate) strict: bool,
}

impl Seen {
    fn nonce(&self, address: &str) -> Option<u32> {
        self.at.get(address).copied().flatten().map(|(n, _)| n)
    }

    fn credits(&self, address: &str) -> Option<u64> {
        self.at.get(address).copied().flatten().map(|(_, c)| c)
    }

    /// The funded addresses.
    fn balances(&self) -> Snapshot {
        (self.at.iter())
            .filter_map(|(a, i)| i.filter(|(_, c)| *c > 0).map(|(_, c)| (a.clone(), c)))
            .collect()
    }
}

/// One "Add from Dash wallet" of this wallet (0.2, `platform_fund.rs`): its
/// lock and the address its apply pays; recorded once the lock is out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FundRecord {
    pub(crate) txid: String,
    pub(crate) duffs: u64,
    /// bech32m.
    pub(crate) address: String,
    /// `Pending` until a proved apply, then `Done`.
    pub(crate) state: PlatformActivityState,
    /// Pending: about what it adds (the lock's credits less the fee
    /// estimate); done: what the apply added, as its proof shows it.
    pub(crate) credits: u64,
    /// Once done: the rise of the address still to be read as the fund's
    /// (module doc), 0 once read.
    #[serde(default)]
    pub(crate) unseen: u64,
    /// The rise of the address read as the fund's while it was pending, at
    /// most the lock's credits (module doc).
    #[serde(default)]
    pub(crate) absorbed: u64,
    /// Done with the estimate, not what an apply's proof showed added.
    #[serde(default)]
    pub(crate) estimated: bool,
    /// The lock's credit output: the fund's lock is the outpoint
    /// (`txid`, `vout`), and evidence about it is by that outpoint.
    #[serde(default)]
    pub(crate) vout: u32,
    /// An apply of its lock released a signature (recorded just before
    /// it): only then may a rise of its address be the fund's while it is
    /// pending.
    #[serde(default)]
    pub(crate) armed: bool,
    /// Made by an apply's arming, for a lock no fund step of this install
    /// recorded (a restored one): only a proved apply completes it.
    #[serde(default)]
    pub(crate) restored: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lock_sent: bool,
    /// A recover of a partly used shield lock's remaining value
    /// (`unfinished_remainder`), not an "Add from Dash wallet".
    #[serde(default)]
    pub(crate) recovered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remainder_credits: Option<u64>,
    /// When each part of `absorbed` was read: a give-back offers each part
    /// to the `FromShielded` records armed before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) claims: Vec<Claim>,
    pub(crate) at: u64,
}

impl FundRecord {
    pub(crate) fn activity(&self) -> PlatformActivity {
        PlatformActivity {
            id: format!("fund-{}", self.txid),
            kind: match self.recovered {
                true => PlatformActivityKind::Recovered,
                false => PlatformActivityKind::FromCore,
            },
            state: self.state,
            pending_dispatch: (self.state == PlatformActivityState::Pending && !self.recovered)
                .then(|| PendingDispatch::from_broadcast_evidence(self.lock_sent)),
            credits: self.credits,
            address: Some(self.address.clone()),
            to: None,
            expected_duffs: None,
            fee_credits: None,
            at: self.at,
            may_land: false,
            estimated: self.estimated,
            contact: None,
            unattributed: false,
            cancels: None,
            top_up: None,
        }
    }

    /// While pending and armed: what of the address's rise may still be
    /// the fund's.
    fn expects(&self) -> u64 {
        if self.state == PlatformActivityState::Pending && self.armed {
            self.remainder_credits
                .unwrap_or_else(|| self.duffs.saturating_mul(CREDITS_PER_DUFF))
                .saturating_sub(self.absorbed)
        } else {
            0
        }
    }

    /// What it is done with: what its apply's `outcome` says it added and
    /// whether that is the estimate, but the estimate where one of `moves` not
    /// read yet drew from its address and the outcome can't be the fund's alone.
    /// A create may have taken its fee alone (F10), which the outcome lacks then.
    fn credited(&self, moves: &[MoveRecord], outcome: (u64, bool)) -> (u64, bool) {
        let alone = self.credits..self.duffs.saturating_mul(CREDITS_PER_DUFF);
        let mut drew = (moves.iter())
            .filter(|m| m.group.is_none())
            .filter(|m| m.state == PlatformActivityState::Pending || m.holds() || m.unread())
            .filter(|m| m.inputs.iter().any(|i| i.address == self.address))
            .peekable();
        if drew.peek().is_some() && !alone.contains(&outcome.0) {
            return (self.credits, true);
        }
        let fee_alone = drew.any(|m| m.kind == MoveKind::Register && !m.answered);
        (outcome.0, outcome.1 || fee_alone)
    }

    /// Takes what a `pending` fund of its address read for what is still to be
    /// read of it: either may have made that rise, and the other one's comes yet.
    /// Its oldest claims go, as a `FromShielded` record takes only later ones.
    fn read_as(&mut self, pending: &mut Self) {
        let n = self.unseen.min(pending.absorbed);
        self.unseen -= n;
        self.absorbed += n;
        pending.absorbed -= n;
        let claimed: u64 = pending.claims.iter().map(|c| c.credits).sum();
        let mut over = claimed.saturating_sub(pending.absorbed);
        for claim in &mut pending.claims {
            let less = over.min(claim.credits);
            claim.credits -= less;
            over -= less;
        }
        pending.claims.retain(|c| c.credits > 0);
    }

    /// Done as `credits` added, of which what was read while pending is no
    /// longer to read. Completed with the estimate after a smaller rise was
    /// read, the rest stays to read: at most the estimate's excess over
    /// the rise (Platform's fee above its minimum), it comes off the next
    /// rise of the address.
    fn complete(&mut self, credits: u64, estimated: bool) {
        self.state = PlatformActivityState::Done;
        self.credits = credits;
        self.unseen = credits.saturating_sub(self.absorbed);
        self.estimated = estimated;
    }

    /// A pending, unarmed record of the fund lock at `outpoint`.
    fn pending((outpoint, duffs): (OutPoint, u64), address: String, credits: u64) -> Self {
        Self {
            txid: outpoint.txid.to_string(),
            duffs,
            address,
            state: PlatformActivityState::Pending,
            credits,
            unseen: 0,
            absorbed: 0,
            estimated: false,
            vout: outpoint.vout,
            armed: false,
            restored: false,
            lock_sent: false,
            recovered: false,
            remainder_credits: None,
            claims: Vec::new(),
            at: unix_now(),
        }
    }

    /// Ended without an apply of this install's (module doc): no rise is
    /// the fund's, and what it absorbed is given back
    /// ([`Self::give_back`]). Its writes.
    fn close(&mut self, shielded: &mut [FromShieldedRecord]) -> Result<Vec<Write>, PlatformError> {
        let mut writes = self.give_back(shielded)?;
        self.state = PlatformActivityState::Failed;
        self.unseen = 0;
        self.armed = false;
        writes.push(fund_write(self)?);
        Ok(writes)
    }

    /// What it absorbed of its address's rise (as the fund's, while
    /// pending): first the `FromShielded` records of the address armed
    /// before each part was read take what they still lack, the rest is an
    /// `incoming` row again, once.
    fn give_back(
        &mut self,
        shielded: &mut [FromShieldedRecord],
    ) -> Result<Vec<Write>, PlatformError> {
        let claims = std::mem::take(&mut self.claims);
        let left = std::mem::take(&mut self.absorbed).saturating_sub(reclaim(
            shielded,
            &self.address,
            &claims,
        ));
        released(&self.address, left, &self.txid)
    }

    /// After Platform's unproved "already consumed" of its lock, its
    /// writes and whether the record is kept: an own fund whose apply
    /// released a signature completes with `estimate`; one that never
    /// signed closes; a restored lock's record is removed, as no fund of
    /// this install's is shown to have reached the address. Closed or
    /// removed, what it absorbed is given back.
    fn reported(
        &mut self,
        estimate: u64,
        shielded: &mut [FromShieldedRecord],
    ) -> Result<(Vec<Write>, bool), PlatformError> {
        if self.restored {
            let mut writes = self.give_back(shielded)?;
            writes.push(fund_delete(&self.txid));
            return Ok((writes, false));
        }
        if self.armed {
            self.complete(estimate, true);
            return Ok((vec![fund_write(self)?], true));
        }
        Ok((self.close(shielded)?, true))
    }

    fn outpoint(&self) -> Option<OutPoint> {
        Some(OutPoint::new(self.txid.parse().ok()?, self.vout))
    }
}

/// Where a [`FromShieldedRecord`]'s credits come from. Tagged, so a later
/// source can carry its own fields (C-funding F13's registration refund
/// names its draft).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum FromShieldedSource {
    /// `unshield_to_platform`: armed by the dispatch hook's accept, settled
    /// by the spend's artifact.
    Unshield,
    /// The refund of the registration `draft`'s Shielded-funded create
    /// that executed as Platform's fallback (C-funding F13): written done
    /// and armed only once its proof is read
    /// ([`arm_registration_refund`]), `credits` the most it can return.
    Registration { draft: i64 },
}

/// Credits on their way from the wallet's shielded notes to one of its
/// Platform addresses (C-routes C1-9), so the address's rise is no
/// `incoming` row. Written unarmed before the spend's dispatch artifact
/// and armed after it, before any send; only an armed record is a row.
/// Armed, while pending it absorbs a rise of `to` up to `credits`; it is
/// `done` only once its artifact reads executed (what it did not absorb is
/// then the first rise's still to read, as an applied fund's), and
/// `failed` once its artifact reads not executed, what it absorbed going
/// first to the other records of `to` and the rest given back as
/// `incoming`. It holds no address nonce and never blocks a move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FromShieldedRecord {
    /// The spend's shielded activity id, hex: its dispatch artifact's key.
    pub(crate) activity: String,
    /// Platform's hash of the spend's transition, hex.
    pub(crate) st_hash: String,
    pub(crate) source: FromShieldedSource,
    /// bech32m.
    pub(crate) to: String,
    /// What the transition credits `to`.
    pub(crate) credits: u64,
    pub(crate) state: PlatformActivityState,
    /// Only an armed record absorbs a rise while pending.
    pub(crate) armed: bool,
    /// When it was armed (unix nanoseconds): a rise read before then is
    /// never its own.
    #[serde(default)]
    pub(crate) armed_at: u64,
    /// The rise of `to` read as its own while pending, part by part.
    #[serde(default)]
    pub(crate) claims: Vec<Claim>,
    /// Once done: the rise of `to` still to be read as the record's, up to
    /// the first comparable read above `done_height`.
    #[serde(default)]
    pub(crate) unseen: u64,
    /// Once done: what that read did not show as its own (another record
    /// read it first, or it rose in a net fall). Only a give-back of a
    /// rise read after it was armed is its own again, never a later rise.
    #[serde(default)]
    pub(crate) unclaimed: u64,
    /// The baseline's height when it was settled done.
    #[serde(default)]
    pub(crate) done_height: u64,
    pub(crate) at: u64,
    /// The identity top-up the move is for (#2701), so a restart between
    /// its two steps finds the move already made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) top_up: Option<TopUpIntent>,
}

/// A part of an address's rise a record read as its own, and when
/// (unix nanoseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Claim {
    pub(crate) at: u64,
    pub(crate) credits: u64,
}

fn now_nanos() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

/// Offers each of `claims`, parts of `address`'s rise another record had
/// read as its own, to the `FromShielded` records of `address` armed
/// before that part was read, the oldest first ([`FromShieldedRecord::
/// take_over`]). What they took.
fn reclaim(shielded: &mut [FromShieldedRecord], address: &str, claims: &[Claim]) -> u64 {
    let mut took = 0;
    for claim in claims {
        let mut left = claim.credits;
        for record in shielded.iter_mut().filter(|r| r.to == address) {
            if left == 0 {
                break;
            }
            let n = record.take_over(Claim {
                at: claim.at,
                credits: left,
            });
            left -= n;
            took += n;
        }
    }
    took
}

impl FromShieldedRecord {
    /// A pending record of the spend `activity` crediting `to`, not yet
    /// armed.
    pub(crate) fn staged(
        source: FromShieldedSource,
        (activity, st_hash): ([u8; 32], [u8; 32]),
        to: String,
        credits: u64,
    ) -> Self {
        Self {
            activity: hex::encode(activity),
            st_hash: hex::encode(st_hash),
            source,
            to,
            credits,
            state: PlatformActivityState::Pending,
            armed: false,
            armed_at: 0,
            claims: Vec::new(),
            unseen: 0,
            unclaimed: 0,
            done_height: 0,
            at: unix_now(),
            top_up: None,
        }
    }

    /// The `id` of its activity row.
    pub(crate) fn id(&self) -> String {
        format!("from-shielded-{}", self.activity)
    }

    /// What its row shows: a refund only what a read showed of it.
    fn shown(&self) -> u64 {
        match self.source {
            FromShieldedSource::Unshield => self.credits,
            FromShieldedSource::Registration { .. } => {
                (self.credits).saturating_sub(self.unseen.saturating_add(self.unclaimed))
            }
        }
    }

    /// Whether it is a row: armed, and a refund only once a read showed it.
    fn listed(&self) -> bool {
        self.armed
            && match self.source {
                FromShieldedSource::Unshield => true,
                FromShieldedSource::Registration { .. } => self.shown() > 0,
            }
    }

    fn activity(&self) -> PlatformActivity {
        PlatformActivity {
            id: self.id(),
            kind: match self.source {
                FromShieldedSource::Unshield => PlatformActivityKind::FromShielded,
                FromShieldedSource::Registration { .. } => PlatformActivityKind::RegistrationRefund,
            },
            state: self.state,
            pending_dispatch: (self.state == PlatformActivityState::Pending
                && matches!(self.source, FromShieldedSource::Unshield))
            .then_some(PendingDispatch::Queued),
            credits: self.shown(),
            address: Some(self.to.clone()),
            to: None,
            expected_duffs: None,
            fee_credits: None,
            at: self.at,
            may_land: self.state == PlatformActivityState::Pending,
            estimated: false,
            contact: None,
            unattributed: false,
            cancels: None,
            top_up: self.top_up.clone(),
        }
    }

    fn absorbed(&self) -> u64 {
        self.claims.iter().map(|c| c.credits).sum()
    }

    fn expects(&self) -> u64 {
        if self.state == PlatformActivityState::Pending && self.armed {
            self.credits.saturating_sub(self.absorbed())
        } else {
            0
        }
    }

    /// Reads `credits` of its address's rise as its own, now.
    fn absorb(&mut self, credits: u64, at: u64) {
        if credits > 0 {
            self.claims.push(Claim { at, credits });
        }
    }

    fn executed(&mut self, height: u64) {
        self.state = PlatformActivityState::Done;
        self.unseen = self.credits.saturating_sub(self.absorbed());
        self.done_height = height;
    }

    /// Failed, what it absorbed given back once: to the records of its
    /// address armed before each part was read, the rest as `incoming`.
    /// That row's write.
    fn not_executed(
        &mut self,
        others: &mut [FromShieldedRecord],
    ) -> Result<Vec<Write>, PlatformError> {
        self.state = PlatformActivityState::Failed;
        self.unseen = 0;
        let claims = std::mem::take(&mut self.claims);
        let total: u64 = claims.iter().map(|c| c.credits).sum();
        let left = total - reclaim(others, &self.to, &claims);
        released(&self.to, left, &self.id())
    }

    /// Takes up to `claim.credits` of a rise of `to` another record had
    /// read as its own, if armed before it was read: a pending record up
    /// to what it still expects, a done one up to what it has still to
    /// read, then what it never read. What it took.
    fn take_over(&mut self, claim: Claim) -> u64 {
        if !self.armed || self.armed_at >= claim.at {
            return 0;
        }
        match self.state {
            PlatformActivityState::Pending => {
                let n = self.expects().min(claim.credits);
                self.absorb(n, claim.at);
                n
            }
            PlatformActivityState::Done => {
                let seen = self.unseen.min(claim.credits);
                self.unseen -= seen;
                let late = self.unclaimed.min(claim.credits - seen);
                self.unclaimed -= late;
                seen + late
            }
            _ => 0,
        }
    }
}

/// `credits` of `address`'s rise that a record had read as its own, an
/// `incoming` row again (none for 0), its key unique by `tag`.
fn released(address: &str, credits: u64, tag: &str) -> Result<Vec<Write>, PlatformError> {
    if credits == 0 {
        return Ok(Vec::new());
    }
    let at = unix_now();
    let row = PlatformActivity {
        id: format!("released-{at}-{tag}"),
        kind: PlatformActivityKind::Incoming,
        state: PlatformActivityState::Done,
        pending_dispatch: None,
        credits,
        address: Some(address.to_owned()),
        to: None,
        expected_duffs: None,
        fee_credits: None,
        at,
        may_land: false,
        estimated: false,
        contact: None,
        unattributed: false,
        cancels: None,
        top_up: None,
    };
    let key = format!("{ROW_PREFIX}{at:020}/released/{tag}");
    Ok(vec![(key, Some(json(&row)?))])
}

/// Writes `record`, unarmed, from the dispatch hook's accept before the
/// spend's artifact. A record of the spend already there stands, but for
/// an unarmed one of another transition (the library armed the activity
/// again before any artifact). Under the move lock, which the hook takes
/// after the shielded wallet lock (C-routes §0 lock order).
pub(crate) async fn stage_from_shielded(
    session: &NetworkSession,
    wallet: WalletId,
    record: FromShieldedRecord,
) -> Result<(), PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    if let Some(old) = store.shielded_record(&record.activity).await?
        && (old.armed || old.st_hash == record.st_hash)
    {
        return Ok(());
    }
    #[cfg(test)]
    if tests::outcome_write_fails(&store.appdb) {
        return Err(PlatformError::Storage {
            detail: "injected".into(),
        });
    }
    store.commit(vec![from_shielded_write(&record)?]).await
}

/// Arms the record of the spend `activity`, after its artifact and before
/// any send of it: from the dispatch hook's accept, and again from its
/// admission of a re-send, so a spend whose arming a stop cut off is armed
/// before it leaves (C-routes C1-9). Whether the spend has a pending record,
/// armed now or before; `false` when it has none, or its record is settled.
/// A record of another transition than `st_hash` is an error: that send is
/// not the record's.
pub(crate) async fn arm_from_shielded(
    session: &NetworkSession,
    wallet: WalletId,
    (activity, st_hash): ([u8; 32], [u8; 32]),
) -> Result<bool, PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    let Some(mut record) = store.shielded_record(&hex::encode(activity)).await? else {
        return Ok(false);
    };
    if record.st_hash != hex::encode(st_hash) {
        return Err(PlatformError::Internal {
            detail: "the FromShielded record is of another transition".into(),
        });
    }
    if record.state != PlatformActivityState::Pending {
        return Ok(false);
    }
    if !record.armed {
        #[cfg(test)]
        if tests::arm_write_fails(&store.appdb) {
            return Err(PlatformError::Storage {
                detail: "injected".into(),
            });
        }
        record.armed = true;
        record.armed_at = now_nanos();
        store.commit(vec![from_shielded_write(&record)?]).await?;
    }
    Ok(true)
}

/// Where the unshield `activity` pays, by its record (bech32m). `None` when
/// it has none, or one that does not parse.
pub(crate) async fn from_shielded_to(
    session: &NetworkSession,
    wallet: WalletId,
    activity: [u8; 32],
) -> Result<Option<String>, PlatformError> {
    let key = format!("{FROM_SHIELDED_PREFIX}{}", hex::encode(activity));
    let value = (Store::of(session, wallet)?)
        .blocking(move |db, scope| db.setting(scope, &key))
        .await?;
    Ok(value
        .and_then(|v| serde_json::from_str::<FromShieldedRecord>(&v).ok())
        .map(|r| r.to))
}

/// The height of the wallet's Platform address activity baseline: no rise
/// above it has been read as anyone's yet. 0 before the first read.
pub(crate) async fn activity_height(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<u64, PlatformError> {
    let store = Store::of(session, wallet)?;
    Ok(store.baseline().await?.map_or(0, |b| b.height))
}

/// Writes the refund record of the registration `draft`'s create, the spend
/// `activity`, once the create is proved executed as Platform's fallback
/// (C-funding F13): done and armed, at most `cap` credits of `to`'s rise
/// still to read as its own, from the first read at or above `executed_by`
/// (the height its nullifiers were proved spent at) back. Only while no
/// read since `named_at` (the activity's height when the hook named the
/// create, before it could execute) may have shown the refund: otherwise
/// that read showed it as `incoming`, and the record claims nothing. One
/// record per spend; under the move lock, which callers take after the
/// shielded wallet lock (C-routes §0).
pub(crate) async fn arm_registration_refund(
    session: &NetworkSession,
    wallet: WalletId,
    (activity, st_hash): ([u8; 32], [u8; 32]),
    (draft, to, cap): (i64, String, u64),
    (named_at, executed_by): (u64, u64),
) -> Result<(), PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    if store
        .shielded_record(&hex::encode(activity))
        .await?
        .is_some()
    {
        return Ok(());
    }
    let unread = store
        .baseline()
        .await?
        .is_none_or(|baseline| baseline.height <= named_at || !baseline.balances.contains_key(&to));
    let mut record = FromShieldedRecord::staged(
        FromShieldedSource::Registration { draft },
        (activity, st_hash),
        to,
        if unread { cap } else { 0 },
    );
    record.state = PlatformActivityState::Done;
    record.armed = true;
    record.armed_at = now_nanos();
    record.unseen = record.credits;
    record.done_height = executed_by.saturating_sub(1);
    store.commit(vec![from_shielded_write(&record)?]).await
}

/// The wallet's `FromShielded` records, each pending one settled by its
/// spend's artifact as the dispatch journal reads it now: executed by the
/// library's own proof of it, or by the release's proof of a refused first
/// send that published a padding nullifier (every nullifier it published
/// proved spent, one of them no other spend can take), `done`; not executed, `failed`, what it
/// absorbed taken over by the other records of its address armed before
/// it was read, the oldest first, and the rest given back. An artifact
/// that cannot be read, or reads anything else (an execution the library
/// could not tie to this spend among them), settles nothing.
async fn from_shielded(
    session: &NetworkSession,
    wallet: WalletId,
    store: &Store,
) -> Result<(Vec<FromShieldedRecord>, bool), PlatformError> {
    use dw_appdb::dispatch::ArtifactStatus;
    let mut records = store.shielded_records().await?;
    let before = records.clone();
    let height = store.baseline().await?.map_or(0, |b| b.height);
    let mut writes = Vec::new();
    for i in 0..records.len() {
        // An unarmed record's spend never left: nothing settles it.
        if records[i].state != PlatformActivityState::Pending || !records[i].armed {
            continue;
        }
        let Some(activity) = hex32(&records[i].activity) else {
            continue;
        };
        let artifact = match session.leases.shielded_artifact(wallet, activity).await {
            Ok(Some(a)) if a.st_hash.map(hex::encode).as_deref() == Some(&records[i].st_hash) => a,
            Ok(_) => continue,
            Err(e) => {
                tracing::warn!(%e, "a FromShielded record's artifact could not be read");
                continue;
            }
        };
        match artifact.status {
            ArtifactStatus::Executed if super::shielded_release::proves_execution(&artifact) => {
                records[i].executed(height)
            }
            ArtifactStatus::NotExecuted => {
                let mut record = records[i].clone();
                records[i].state = PlatformActivityState::Failed;
                writes.extend(record.not_executed(&mut records)?);
                records[i] = record;
            }
            _ => {}
        }
    }
    writes.extend(shielded_writes(&records, &before)?);
    let changed = !writes.is_empty();
    if changed {
        commit_outcome(store, writes).await?;
    }
    Ok((records, changed))
}

/// The writes of the records of `records` that differ from `before`.
fn shielded_writes(
    records: &[FromShieldedRecord],
    before: &[FromShieldedRecord],
) -> Result<Vec<Write>, PlatformError> {
    (records.iter().zip(before))
        .filter(|(r, was)| r != was)
        .map(|(r, _)| from_shielded_write(r))
        .collect()
}

/// **Test only**: the wallet's `FromShielded` records as stored.
#[cfg(test)]
pub(crate) async fn from_shielded_records(
    session: &NetworkSession,
    wallet: WalletId,
) -> Vec<FromShieldedRecord> {
    Store::of(session, wallet)
        .unwrap()
        .shielded_records()
        .await
        .unwrap()
}

fn hex32(text: &str) -> Option<[u8; 32]> {
    hex::decode(text).ok()?.try_into().ok()
}

/// What a read knows of the wallet's fund locks
/// (`unfinished_funds::fund_evidence`), each by outpoint.
#[derive(Debug, Default)]
pub(crate) struct FundEvidence {
    /// Applied: the library's proved `Consumed`, or recorded settled.
    pub(crate) done: HashSet<OutPoint>,
    /// A legacy zero-remainder proof, usable only for the armed recovery of that lock.
    pub(crate) used_up_shields: HashSet<OutPoint>,
    pub(crate) shielded_proofs_read: bool,
    pub(crate) unread_lock_status: HashSet<OutPoint>,
    /// Platform's "already consumed" for that outpoint, unproved.
    pub(crate) reported: HashSet<OutPoint>,
    /// Every fund lock the library tracks, any status.
    pub(crate) tracked: HashSet<OutPoint>,
    pub(crate) tracked_shields: HashSet<OutPoint>,
    /// Locks whose exact outpoint has been seen locked on Core.
    pub(crate) sent: HashSet<OutPoint>,
    /// SPV and the wallet's scan caught up: a lock not tracked now is gone.
    pub(crate) caught_up: bool,
}

/// The addresses whose fund apply runs now, per wallet, with how many runs.
pub(crate) type FundHolds = Arc<Mutex<HashMap<WalletId, BTreeMap<String, usize>>>>;

/// While it lives, the reads of the wallet's activity do not compare
/// `address` (module doc): its rise is the fund's once the apply is proved.
pub(crate) struct FundHold {
    holds: FundHolds,
    wallet: WalletId,
    address: String,
}

impl FundHold {
    fn new(holds: &FundHolds, wallet: WalletId, address: String) -> Self {
        let mut of = holds.lock().unwrap_or_else(PoisonError::into_inner);
        *(of.entry(wallet).or_default())
            .entry(address.clone())
            .or_default() += 1;
        Self {
            holds: Arc::clone(holds),
            wallet,
            address,
        }
    }
}

impl Drop for FundHold {
    fn drop(&mut self) {
        let mut holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(of) = holds.get_mut(&self.wallet) {
            if let Some(n) = of.get_mut(&self.address) {
                *n -= 1;
                if *n == 0 {
                    of.remove(&self.address);
                }
            }
            if of.is_empty() {
                holds.remove(&self.wallet);
            }
        }
    }
}

/// Holds `address` out of the wallet's activity reads ([`FundHold`]),
/// taken under their lock: a read either ran wholly before it or sees it.
/// The fund lock, when held, is taken before this one, never after.
pub(crate) async fn hold_fund(
    session: &NetworkSession,
    wallet: WalletId,
    address: String,
) -> FundHold {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    FundHold::new(&session.platform.fund_holds, wallet, address)
}

/// The addresses the wallet's running fund applies hold.
pub(crate) fn fund_holds(session: &NetworkSession, wallet: WalletId) -> BTreeSet<String> {
    let holds = (session.platform.fund_holds.lock()).unwrap_or_else(PoisonError::into_inner);
    holds
        .get(&wallet)
        .map_or_else(BTreeSet::new, |of| of.keys().cloned().collect())
}

/// Records fund `txid`'s lock out, paying `address`, about `credits` to
/// add; a record of it already there stands.
pub(crate) async fn record_fund(
    session: &NetworkSession,
    wallet: WalletId,
    (outpoint, duffs): (OutPoint, u64),
    address: String,
    credits: u64,
    lock_sent: bool,
) -> Result<(), PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    let txid = outpoint.txid.to_string();
    if store.fund(&txid).await?.is_some() {
        return Ok(());
    }
    let record = FundRecord {
        lock_sent,
        ..FundRecord::pending((outpoint, duffs), address, credits)
    };
    store.commit(vec![fund_write(&record)?]).await
}

/// Fund `txid`'s record, if it has one.
pub(crate) async fn fund_record(
    session: &NetworkSession,
    wallet: WalletId,
    txid: &str,
) -> Result<Option<FundRecord>, PlatformError> {
    let store = Store::of(session, wallet)?;
    store.fund(txid).await
}

/// What [`arm_fund`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arming {
    /// The lock had no record (a restored one): made, armed.
    Made,
    /// Its record armed now: pending unarmed, or closed (the lock came
    /// back), pending again.
    Armed,
    /// Arming status unchanged. A recover's estimate may have been refreshed.
    Unchanged,
}

/// Records that an apply of the fund lock at `outpoint` is about to
/// release a signature: its record armed (module doc), made first for a
/// lock that has none (a restored one: paying `address`, about
/// `credits`; `recovered` for a recover's, `unfinished_remainder`).
pub(crate) async fn arm_fund(
    session: &NetworkSession,
    wallet: WalletId,
    lock: (OutPoint, u64),
    address: String,
    credits: u64,
    remainder_credits: Option<u64>,
) -> Result<Arming, PlatformError> {
    let one = wallet_lock(wallet);
    let _one = one.lock().await;
    let store = Store::of(session, wallet)?;
    let (record, arming) = match store.fund(&lock.0.txid.to_string()).await? {
        Some(mut r)
            if matches!(
                r.state,
                PlatformActivityState::Pending | PlatformActivityState::Failed
            ) =>
        {
            let arming = if r.state == PlatformActivityState::Failed || !r.armed {
                r.state = PlatformActivityState::Pending;
                r.armed = true;
                Arming::Armed
            } else {
                Arming::Unchanged
            };
            if remainder_credits.is_some() && r.recovered {
                r.duffs = lock.1;
                r.credits = credits;
                r.remainder_credits = remainder_credits;
            } else if arming == Arming::Unchanged {
                return Ok(arming);
            }
            (r, arming)
        }
        Some(_) => return Ok(Arming::Unchanged),
        None => {
            let r = FundRecord {
                armed: true,
                restored: true,
                recovered: remainder_credits.is_some(),
                remainder_credits,
                ..FundRecord::pending(lock, address, credits)
            };
            (r, Arming::Made)
        }
    };
    store.commit(vec![fund_write(&record)?]).await?;
    Ok(arming)
}

/// Undoes [`arm_fund`]'s `arming` when no signature was released after
/// all: the record it made is removed, the one it armed disarmed.
pub(crate) async fn disarm_fund(
    session: &NetworkSession,
    wallet: WalletId,
    txid: &str,
    arming: Arming,
) -> Result<(), PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    let Some(record) = pending_fund(&store, txid).await? else {
        return Ok(());
    };
    let write = match arming {
        Arming::Unchanged => return Ok(()),
        Arming::Made => fund_delete(txid),
        Arming::Armed => fund_write(&FundRecord {
            armed: false,
            ..record
        })?,
    };
    store.commit(vec![write]).await
}

/// Platform answered "already consumed" for fund `txid`'s lock
/// ([`FundRecord::reported`]).
pub(crate) async fn fund_used(
    session: &NetworkSession,
    wallet: WalletId,
    txid: &str,
    estimate: u64,
) -> Result<(), PlatformError> {
    let lock = wallet_lock(wallet);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet)?;
    let Some(mut record) = pending_fund(&store, txid).await? else {
        return Ok(());
    };
    let mut shielded = store.shielded_records().await?;
    let before = shielded.clone();
    let (mut writes, _) = record.reported(estimate, &mut shielded)?;
    writes.extend(shielded_writes(&shielded, &before)?);
    commit_outcome(&store, writes).await?;
    store.applied_here(&record, false);
    Ok(())
}

/// Fund `txid`'s record while it is pending.
async fn pending_fund(store: &Store, txid: &str) -> Result<Option<FundRecord>, PlatformError> {
    Ok((store.fund(txid).await?).filter(|r| r.state == PlatformActivityState::Pending))
}

/// The address fund `txid`'s record names, if it has one.
pub(crate) async fn fund_address(
    session: &NetworkSession,
    wallet: WalletId,
    txid: &str,
) -> Result<Option<String>, PlatformError> {
    Ok(fund_record(session, wallet, txid).await?.map(|r| r.address))
}

/// Records fund `txid` applied, `credited` added to `address` (the
/// estimate when `estimated`), once, and returns the credits it recorded. A
/// move that drew from the address and is not read yet may be in the measured
/// `credited`: where a fund alone can't have added that, it is the estimate
/// ([`Fall`]). A group's fall is left as it is.
pub(crate) async fn fund_applied(
    session: &NetworkSession,
    wallet: WalletId,
    lock: (OutPoint, u64),
    address: String,
    (credited, estimated): (u64, bool),
) -> Result<u64, PlatformError> {
    let one = wallet_lock(wallet);
    let _one = one.lock().await;
    let store = Store::of(session, wallet)?;
    let mut record = match store.fund(&lock.0.txid.to_string()).await? {
        Some(r) if r.state == PlatformActivityState::Done => return Ok(r.credits),
        Some(r) => r,
        None => FundRecord {
            armed: true,
            ..FundRecord::pending(lock, address, credited)
        },
    };
    let measured = !estimated;
    let (credited, estimated) = record.credited(&store.moves().await?, (credited, estimated));
    record.complete(credited, estimated);
    commit_outcome(&store, vec![fund_write(&record)?]).await?;
    store.applied_here(&record, measured);
    Ok(credited)
}

/// Ends each pending fund of `funds` its lock's evidence `ev` decides
/// (module doc), but not one whose apply runs now (its address `held`: its
/// settle records it): applied, it completes with its estimate; reported
/// used, as [`FundRecord::reported`]; gone from the library unarmed, it
/// closes.
async fn reconcile(
    store: &Store,
    funds: &mut Vec<FundRecord>,
    ev: &FundEvidence,
    held: &BTreeSet<String>,
) -> Result<bool, PlatformError> {
    let mut writes = Vec::new();
    let mut removed = HashSet::new();
    let mut shielded = store.shielded_records().await?;
    let shielded_before = shielded.clone();
    for fund in funds.iter_mut() {
        let at = (fund.state == PlatformActivityState::Pending && !held.contains(&fund.address))
            .then(|| fund.outpoint())
            .flatten();
        let Some(at) = at else {
            continue;
        };
        if ev.done.contains(&at)
            || (fund.recovered && fund.armed && ev.used_up_shields.contains(&at))
        {
            fund.complete(fund.credits, true);
            writes.push(fund_write(fund)?);
        } else if ev.reported.contains(&at) {
            let (ended, kept) = fund.reported(fund.credits, &mut shielded)?;
            writes.extend(ended);
            if !kept {
                removed.insert(fund.txid.clone());
            }
        } else if ev.caught_up
            && if fund.recovered {
                ev.shielded_proofs_read
                    && !ev.unread_lock_status.contains(&at)
                    && !ev.tracked_shields.contains(&at)
            } else {
                !fund.armed && !ev.tracked.contains(&at)
            }
        {
            writes.extend(fund.close(&mut shielded)?);
        }
        store.applied_here(fund, false);
    }
    writes.extend(shielded_writes(&shielded, &shielded_before)?);
    funds.retain(|f| !removed.contains(&f.txid));
    let changed = !writes.is_empty();
    if changed {
        store.commit(writes).await?;
    }
    Ok(changed)
}

impl MoveRecord {
    fn activity(&self) -> PlatformActivity {
        let (credits, to, expected_duffs) = match &self.group {
            Some(g) => (g.debit.unwrap_or(self.credits), g.to.clone(), None),
            None => (
                self.debit(),
                Some(self.to.clone()),
                matches!(self.kind, MoveKind::ToCore | MoveKind::ToContact)
                    .then_some(self.expected_duffs),
            ),
        };
        PlatformActivity {
            id: self.id.clone(),
            kind: match self.kind {
                MoveKind::ToCore => PlatformActivityKind::MoveToCore,
                MoveKind::Transfer => PlatformActivityKind::Send,
                MoveKind::ToContact => PlatformActivityKind::ContactPayment,
                MoveKind::ToIdentity | MoveKind::Register => PlatformActivityKind::ToIdentity,
                MoveKind::ToShielded => PlatformActivityKind::ToShielded,
            },
            state: self.state,
            pending_dispatch: (self.state == PlatformActivityState::Pending
                && self.kind == MoveKind::ToCore)
                .then(|| {
                    if self.answered || self.signed {
                        PendingDispatch::from_broadcast_evidence(self.answered)
                    } else {
                        PendingDispatch::Preparing
                    }
                }),
            credits,
            address: None,
            to,
            expected_duffs,
            fee_credits: self.fee_taken,
            at: self.at,
            may_land: self.holds(),
            estimated: self.estimated(),
            contact: None,
            unattributed: self.winner_unknown(),
            cancels: self.cancel_of.clone(),
            top_up: None,
        }
    }

    /// Settled with no named winner: marked so, or a group's outcome stored
    /// before the mark existed (only such a group has one).
    fn winner_unknown(&self) -> bool {
        self.unattributed || self.group.is_some()
    }

    /// What its inputs give: a send's amount (for Max, before the fee).
    pub(crate) fn given(&self) -> u64 {
        self.inputs.iter().map(|i| i.credits).sum()
    }

    /// What it shows as taken: a move or a contact payout what it may take;
    /// a send or a top-up its amount until it is done, then what it took: its inputs
    /// and, unless the output paid it, the fee the balances show or else
    /// the estimate.
    fn debit(&self) -> u64 {
        if self.kind == MoveKind::ToCore {
            return self.credits;
        }
        if self.kind == MoveKind::ToContact && self.state != PlatformActivityState::Done {
            return self.credits;
        }
        if self.state != PlatformActivityState::Done || self.fee_from_output {
            return self.given();
        }
        self.given()
            .saturating_add(self.fee_taken.unwrap_or(self.fee_credits))
    }

    /// A done send, contact payout or top-up whose fee the balances did not
    /// show: its debit counts the estimate.
    fn estimated(&self) -> bool {
        matches!(
            self.kind,
            MoveKind::Transfer | MoveKind::ToContact | MoveKind::ToIdentity | MoveKind::ToShielded
        ) && self.state == PlatformActivityState::Done
            && self.group.is_none()
            && !self.fee_from_output
            && self.fee_taken.is_none()
    }

    /// Asked again for `amount` to `to`, a send it is: its exact retry.
    fn retried_by(&self, to: &str, amount: WithdrawAmount) -> bool {
        self.kind == MoveKind::Transfer
            && self.cancel_of.is_none()
            && self.to == to
            && match amount {
                WithdrawAmount::All | WithdrawAmount::QuotedAll { .. } => self.fee_from_output,
                WithdrawAmount::Credits { credits } => {
                    !self.fee_from_output
                        && self.inputs.iter().map(|i| i.credits).sum::<u64>() == credits
                }
            }
    }

    /// Its plan again, to sign the same transition: an exact retry of a
    /// send re-signs these terms whatever the balances are now (they only
    /// rose: a spend of them takes their nonces, and that settles it). What
    /// the grant covers for the fee is `limits`' fee bound of its inputs.
    fn replan(&self, limits: &Limits) -> Option<Plan> {
        let inputs: BTreeMap<_, _> = (self.inputs.iter())
            .map(|i| parse(&i.address).map(|a| (a, i.credits)))
            .collect::<Option<_>>()?;
        let fee_source = (self.inputs.iter())
            .find(|i| i.fee_source)
            .or(self.inputs.first())
            .and_then(|i| parse(&i.address))?;
        let reserve = match self.inputs.iter().find(|i| i.fee_source) {
            Some(_) if !self.fee_from_output => limits.fee_bound(inputs.len()),
            _ => 0,
        };
        Some(Plan {
            reserve,
            inputs,
            fee_source,
            fee: self.fee_credits,
            fee_from_output: self.fee_from_output,
        })
    }

    /// What it pays and takes: two moves of one key with equal terms
    /// leave the same history whichever executed.
    fn terms(&self) -> Terms<'_> {
        let mut inputs: Vec<_> = (self.inputs.iter())
            .map(|i| (i.address.as_str(), i.nonce, i.credits))
            .collect();
        inputs.sort();
        (
            (self.kind, self.fee_from_output),
            inputs,
            self.fee_credits,
            self.expected_duffs,
            self.to.as_str(),
        )
    }

    /// The newest cancel of this record that still holds: a cancel of it
    /// again re-signs that one's terms (#762).
    fn held_cancel<'a>(&self, moves: &'a [MoveRecord]) -> Option<&'a MoveRecord> {
        (moves.iter())
            .filter(|m| m.cancel_of.as_deref() == Some(self.id.as_str()) && m.holds())
            .max_by_key(|m| (m.at, m.id.clone()))
    }

    /// Whether it was done on a test network before that was started over: it
    /// says nothing of what happened on this one.
    pub(crate) fn on_old_chain(&self) -> bool {
        self.seen_at == Some(OLD_CHAIN)
    }

    /// Its inputs at their signed nonces: two moves with one key cannot
    /// both execute.
    pub(crate) fn key(&self) -> Vec<(String, u32)> {
        let mut key: Vec<_> = (self.inputs.iter())
            .map(|i| (i.address.clone(), i.nonce))
            .collect();
        key.sort();
        key
    }

    /// It may still execute and is not known done.
    pub(crate) fn holds(&self) -> bool {
        self.can_land && self.state != PlatformActivityState::Done
    }

    /// A fall of its inputs is still to be read as its own.
    fn unread(&self) -> bool {
        self.inputs.iter().any(|i| i.unseen > 0)
    }

    /// `seen` shows every input at or past its signed nonce.
    fn reached(&self, seen: &Seen) -> bool {
        (self.inputs.iter()).all(|i| seen.nonce(&i.address).is_some_and(|n| n >= i.nonce))
    }

    /// `seen` shows some input at or past its signed nonce: the move has
    /// executed, or it never can (another write took that nonce).
    fn touched(&self, seen: &Seen) -> bool {
        (self.inputs.iter()).any(|i| seen.nonce(&i.address).is_some_and(|n| n >= i.nonce))
    }

    /// `seen` shows every input still below its signed nonce.
    fn unused(&self, seen: &Seen) -> bool {
        (self.inputs.iter()).all(|i| seen.nonce(&i.address).is_some_and(|n| n < i.nonce))
    }

    /// Done as `seen` shows it: the fee its fee source lost beyond its amount
    /// (unknown when a balance before is not on record or another input did not
    /// fall by just its own), and each input's fall the move's, its credits and,
    /// on the fee source, the fee.
    fn done(&mut self, seen: &Seen) {
        self.state = PlatformActivityState::Done;
        let beyond: Option<u64> = (self.inputs.iter())
            .map(|i| {
                let fell = (i.before).checked_sub(seen.credits(&i.address).unwrap_or(0))?;
                let beyond = fell.checked_sub(i.credits)?;
                (i.fee_source || beyond == 0).then_some(beyond)
            })
            .sum();
        if self.inputs.iter().all(|i| i.before > 0) {
            self.rule = FALL_RULE;
        }
        if self.fee_from_output {
            // The recipient's output paid the fee: the inputs fell by their
            // amounts alone, and nothing here shows the fee.
            self.fee_taken = None;
            self.answered |= beyond == Some(0);
            for input in &mut self.inputs {
                input.unseen = input.credits;
            }
            return;
        }
        self.fee_taken = beyond;
        let fee = self.fee_taken.unwrap_or(self.fee_credits);
        for input in &mut self.inputs {
            input.unseen = input.credits + if input.fee_source { fee } else { 0 };
        }
    }

    /// The done move's fee and its group's debit are not known, as the balances
    /// read with it did not verify. What its inputs fell by stays that read's: the
    /// same read explains the fall it shows.
    fn debit_unknown(&mut self) {
        self.fee_taken = None;
        if let Some(group) = &mut self.group {
            group.debit = None;
        }
    }

    /// Done for its group (module doc, Moves): the inputs' proved debit
    /// since this move's plan, no payout or fee attributed, and each
    /// input's fall the group's.
    fn done_for_group(&mut self, seen: &Seen, to: Option<String>) {
        self.done(seen);
        self.fee_taken = None;
        let known = self.inputs.iter().all(|i| i.before > 0);
        let fall = |i: &MoveInput| (i.before).saturating_sub(seen.credits(&i.address).unwrap_or(0));
        let debit = known.then(|| self.inputs.iter().map(fall).sum());
        if known {
            for input in &mut self.inputs {
                input.unseen = fall(input);
            }
        }
        self.group = Some(GroupOutcome { debit, to });
    }
}

/// Settles the moves that hold their inputs against `seen` (module doc);
/// the indices of those it changed.
#[cfg(test)]
pub(crate) fn settle(moves: &mut [MoveRecord], seen: &Seen) -> BTreeSet<usize> {
    settle_with(moves, seen, &Exits::new())
}

/// What the withdrawal document of a "Move to Dash wallet" beside a held
/// top-up, send or cancel showed (C-routes C3-9, #762), by the move's id:
/// present or absent, read at or above the proof the nonces were taken in.
/// A move not in it is undecided.
pub(crate) type Exits = BTreeMap<String, bool>;

/// [`settle`], a move that leaves no document (a top-up, a send, a cancel)
/// and the "Move to Dash wallet" at its key decided by `exits` (C-routes
/// C3-9, #762): of the two, the one the move's document names is `done`
/// and the other `failed`, never `replaced`; with no evidence both stay as
/// they were and hold.
pub(crate) fn settle_with(moves: &mut [MoveRecord], seen: &Seen, exits: &Exits) -> BTreeSet<usize> {
    let mut changed = BTreeSet::new();
    let touched: BTreeSet<Vec<(String, u32)>> = (moves.iter())
        .filter(|m| m.holds() && m.touched(seen))
        .map(MoveRecord::key)
        .collect();
    // A payout's group settles on its withdrawals' documents (P8).
    let paying = paying_keys(moves);
    for key in touched.into_iter().filter(|k| !paying.contains(k)) {
        let group: Vec<usize> = (0..moves.len())
            .filter(|&i| moves[i].holds() && moves[i].key() == key)
            .collect();
        if key
            .iter()
            .any(|(a, k)| seen.nonce(a).is_some_and(|n| n < *k))
        {
            for &i in &group {
                moves[i].state = PlatformActivityState::Failed;
                moves[i].can_land = false;
            }
            changed.extend(group);
            continue;
        }
        if !group.iter().any(|&i| moves[i].reached(seen)) {
            continue;
        }
        let order = |i: usize| (moves[i].at, moves[i].id.clone());
        let Some(newest) = group.iter().copied().max_by_key(|&i| order(i)) else {
            continue;
        };
        let of = |pick: fn(MoveKind) -> bool| -> Vec<usize> {
            (group.iter().copied())
                .filter(|&i| pick(moves[i].kind))
                .collect()
        };
        let (top_ups, exit_moves) = (
            of(MoveKind::leaves_no_document),
            of(|k| k == MoveKind::ToCore),
        );
        // Two members that leave no document and differ: nothing could say
        // which executed (`run` never signs such a pair, #762), so the
        // group keeps holding.
        if (top_ups.iter()).any(|&i| moves[i].terms() != moves[top_ups[0]].terms()) {
            continue;
        }
        if !top_ups.is_empty() && !exit_moves.is_empty() {
            let found: Vec<usize> = (exit_moves.iter().copied())
                .filter(|&i| exits.get(&moves[i].id) == Some(&true))
                .collect();
            let present: Vec<usize> = (exit_moves.iter().copied())
                .filter(|&i| found.iter().any(|&f| moves[f].to == moves[i].to))
                .collect();
            let known = (exit_moves.iter()).all(|&i| exits.contains_key(&moves[i].id));
            // Exits paying one address share one document: whichever of
            // them executed, the history is the same (moves' rule for
            // equal terms).
            // Exits of other terms share that document too, and it does not
            // say which of them paid: the newest carries the group's
            // outcome, unattributed, as moves of other terms do below.
            let alike = (present.iter()).all(|&i| moves[i].terms() == moves[present[0]].terms());
            if !present.is_empty() && !alike {
                let newest = present.iter().copied().max_by_key(|&i| order(i));
                let newest = newest.expect("present is not empty");
                let to = Some(moves[newest].to.clone());
                moves[newest].done_for_group(seen, to);
                for &i in group.iter().filter(|&&i| i != newest) {
                    moves[i].state = PlatformActivityState::Failed;
                    moves[i].can_land = false;
                }
                for &i in &present {
                    moves[i].unattributed = true;
                }
                changed.extend(group);
                continue;
            }
            let winner = match present.as_slice() {
                [] if known => top_ups.iter().copied().max_by_key(|&i| order(i)),
                [] => None,
                _ => (present.iter().copied().filter(|&i| moves[i].answered))
                    .max_by_key(|&i| order(i))
                    .or_else(|| present.iter().copied().min_by_key(|&i| order(i))),
            };
            let Some(winner) = winner else {
                continue;
            };
            // A send's identical retry the winner executed in place of.
            let retried: Vec<bool> = (group.iter())
                .map(|&i| {
                    i != winner
                        && moves[i].kind == MoveKind::Transfer
                        && moves[i].terms() == moves[winner].terms()
                })
                .collect();
            for (&i, retried) in group.iter().zip(retried) {
                if i == winner {
                    moves[i].done(seen);
                } else {
                    moves[i].state = if retried {
                        PlatformActivityState::Replaced
                    } else {
                        PlatformActivityState::Failed
                    };
                    moves[i].can_land = false;
                }
            }
            changed.extend(group);
            continue;
        }
        let alike = (group.iter()).all(|&i| moves[i].terms() == moves[newest].terms());
        if alike {
            // Whichever executed, the history is the same.
            let winner = (group.iter().copied().filter(|&i| moves[i].answered))
                .max_by_key(|&i| order(i))
                .or_else(|| group.iter().copied().min_by_key(|&i| order(i)));
            for &i in &group {
                if Some(i) == winner {
                    moves[i].done(seen);
                } else {
                    // A send's identical retry superseded it; a move reads
                    // as failed (0.1).
                    moves[i].state = match moves[i].kind {
                        MoveKind::Transfer => PlatformActivityState::Replaced,
                        MoveKind::ToCore
                        | MoveKind::ToContact
                        | MoveKind::ToIdentity
                        | MoveKind::Register
                        | MoveKind::ToShielded => PlatformActivityState::Failed,
                    };
                    moves[i].can_land = false;
                }
            }
        } else {
            // One of them executed and no proof says which (an answer is a
            // snapshot, not evidence of this transition): the newest
            // carries the group's outcome, the others are replaced by it.
            let to = (group.iter())
                .all(|&i| moves[i].to == moves[newest].to)
                .then(|| moves[newest].to.clone());
            moves[newest].done_for_group(seen, to);
            for &i in group.iter().filter(|&&i| i != newest) {
                moves[i].state = PlatformActivityState::Replaced;
                moves[i].can_land = false;
            }
            for &i in &group {
                moves[i].unattributed = true;
            }
        }
        changed.extend(group);
    }
    for (i, m) in moves.iter_mut().enumerate() {
        // A payout's group has a way out only once a verified read shows its
        // nonces unused.
        if !m.holds() || (!seen.strict && paying.contains(&m.key())) {
            continue;
        }
        match m.seen_at {
            None => {
                m.seen_at = Some(seen.height);
                changed.insert(i);
            }
            Some(after) => {
                if m.state == PlatformActivityState::Pending
                    && seen.height > after
                    && m.unused(seen)
                {
                    m.state = PlatformActivityState::Failed;
                    changed.insert(i);
                }
            }
        }
    }
    changed
}

/// The keys of the holding contact payouts (C-funding P8): their groups
/// settle on documents, never on nonces alone.
fn paying_keys(moves: &[MoveRecord]) -> BTreeSet<Vec<(String, u32)>> {
    (moves.iter())
        .filter(|m| m.kind == MoveKind::ToContact && m.holds())
        .map(MoveRecord::key)
        .collect()
}

/// Each withdrawal's document by move id (C-funding P8): `true` present,
/// `false` absent in a proof at or above the nonce proof's height. A move
/// with no entry is unknown.
pub(crate) type Documents = BTreeMap<String, bool>;

/// The id of the withdrawal document Drive writes when `record` executes:
/// from its first input's nonce and address, and its output script
/// (`rs-drive` `address_credit_withdrawal/v0/transformer.rs:66-82`).
pub(crate) fn withdrawal_id(
    record: &MoveRecord,
    network: Network,
) -> Option<dpp::prelude::Identifier> {
    use dpp::document::Document;
    use dpp::system_data_contracts::withdrawals_contract;
    use dpp::system_data_contracts::withdrawals_contract::v1::document_types::withdrawal as doc;
    let inputs: BTreeMap<PlatformAddress, u32> = (record.inputs.iter())
        .map(|i| parse(&i.address).map(|a| (a, i.nonce)))
        .collect::<Option<_>>()?;
    let (first, nonce) = inputs.first_key_value()?;
    let script = withdrawal::destination(network, &record.to).ok()?;
    let mut entropy = nonce.to_be_bytes().to_vec();
    entropy.extend_from_slice(&first.to_bytes());
    entropy.extend_from_slice(script.as_bytes());
    Some(Document::generate_document_id_v0(
        &withdrawals_contract::ID,
        &withdrawals_contract::OWNER_ID,
        doc::NAME,
        &entropy,
    ))
}

/// A payout's withdrawal document id (hex), kept in its row before it is
/// signed, so a wallet restored without the move record can still find
/// the payout executed.
pub(crate) fn payout_document(record: &MoveRecord, network: Network) -> Option<String> {
    withdrawal_id(record, network).map(|id| hex::encode(id.to_buffer()))
}

/// Whether an answer that settles a move must be verified under `rule`: also
/// when the session can't say.
fn gated(session: &NetworkSession, rule: Rule5) -> bool {
    rule == Rule5::Enforce && (session.live()).map_or(true, |l| l.provenance.fallback_used())
}

/// [`gated`] for what settles a payment to a contact, as its payee is.
fn payouts_gated(session: &NetworkSession) -> bool {
    gated(session, session.trust.strict_rule_5())
}

/// A restored payout's document `id` (hex), verified ([`payouts_gated`]):
/// `Some(true)` once Platform proves it, else `None` (absence proves nothing
/// without the nonce it was signed at).
pub(crate) async fn restored_payout(
    session: &NetworkSession,
    net: &impl MoveNet,
    id: &str,
) -> Option<bool> {
    let bytes: [u8; 32] = hex::decode(id).ok()?.try_into().ok()?;
    let id = dpp::prelude::Identifier::from(bytes);
    let (read, tally) = trust::scoped(net.withdrawal(id)).await;
    let gated = payouts_gated(session);
    match read {
        Ok((true, _)) if !gated || tally.verified() => Some(true),
        Ok(_) => None,
        Err(e) => {
            tracing::info!("reading a restored payout's document: {e}");
            None
        }
    }
}

/// The documents [`settle_payouts`] needs at `seen`: those of every member
/// of a holding payout's group with a nonce `seen` shows taken. A read that
/// fails or does not verify ([`payouts_gated`]) adds nothing, nor does an
/// absence older than `seen` or beside a `seen` that did not verify. A
/// document present is final (the withdrawals contract owns it, so no user
/// removes it).
async fn documents(
    session: &NetworkSession,
    net: &impl MoveNet,
    moves: &[MoveRecord],
    seen: &Seen,
) -> Documents {
    let network = session.vault.network();
    let mut docs = Documents::new();
    for key in paying_keys(moves) {
        let group = (moves.iter()).filter(|m| m.holds() && m.key() == key);
        if !group.clone().any(|m| m.touched(seen)) {
            continue;
        }
        let mut by_document = BTreeMap::<_, Vec<_>>::new();
        for m in group {
            if let Some(id) = withdrawal_id(m, network) {
                by_document.entry(id).or_default().push(&m.id);
            }
        }
        for (id, members) in by_document {
            let (read, tally) = trust::scoped(net.withdrawal(id)).await;
            let gated = payouts_gated(session);
            match read {
                Ok(_) if gated && !tally.verified() => {}
                Ok((present, height)) if present || (seen.strict && height >= seen.height) => {
                    docs.extend(members.into_iter().map(|id| (id.clone(), present)));
                }
                Ok(_) => {}
                Err(e) => tracing::info!(%id, "reading a withdrawal's document: {e}"),
            }
        }
    }
    docs
}

/// Settles each holding payout's group with a nonce `seen` shows taken, on
/// `docs` (C-funding P8): the payout's document present, it is `done` and
/// the others `failed`; absent, the member whose document is present is
/// `done`, or the newest present member is done for the group when their
/// terms differ. With none present every member is `failed` unless a cancel
/// can be settled. While a required document is unknown, the group holds.
pub(crate) fn settle_payouts(
    moves: &mut [MoveRecord],
    seen: &Seen,
    docs: &Documents,
) -> BTreeSet<usize> {
    let mut changed = BTreeSet::new();
    for key in paying_keys(moves) {
        let group: Vec<usize> = (0..moves.len())
            .filter(|&i| moves[i].holds() && moves[i].key() == key)
            .collect();
        if !group.iter().any(|&i| moves[i].touched(seen)) {
            continue;
        }
        let doc = |i: usize| docs.get(&moves[i].id).copied();
        let Some(payout) = group
            .iter()
            .copied()
            .find(|&i| moves[i].kind == MoveKind::ToContact)
        else {
            continue;
        };
        let order = |i: usize| (moves[i].at, moves[i].id.clone());
        let present: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&i| i != payout && doc(i) == Some(true))
            .collect();
        let unknown_winner = present
            .iter()
            .copied()
            .max_by_key(|&i| order(i))
            .filter(|&newest| {
                let terms = moves[newest].terms();
                doc(payout) != Some(true) && present.iter().any(|&i| moves[i].terms() != terms)
            });
        let to = unknown_winner.and_then(|i| {
            present
                .iter()
                .all(|&j| moves[j].to == moves[i].to)
                .then(|| moves[i].to.clone())
        });
        let confirmed = unknown_winner
            .or_else(|| {
                present
                    .iter()
                    .copied()
                    .filter(|&i| moves[i].answered)
                    .max_by_key(|&i| order(i))
            })
            .or_else(|| present.iter().copied().min_by_key(|&i| order(i)));
        // A cancel leaves no document (#762): every withdrawal's absent, it
        // is the one that executed.
        let cancel = (group.iter().copied())
            .filter(|&i| moves[i].cancel_of.is_some() && moves[i].reached(seen))
            .max_by_key(|&i| (moves[i].at, moves[i].id.clone()));
        let absent = (group.iter().copied())
            .filter(|&i| moves[i].kind.withdraws())
            .all(|i| doc(i) == Some(false));
        let winner = match (doc(payout), confirmed) {
            (Some(true), _) => Some(payout),
            (_, Some(exit)) => Some(exit),
            (Some(false), None) if absent && cancel.is_some() => cancel,
            // Another write took some of the key's nonces: none of its
            // members executed, and none can.
            (Some(false), None) if absent && !moves[payout].reached(seen) => None,
            (Some(false), None) if group.iter().all(|&i| doc(i) == Some(false)) => None,
            _ => continue,
        };
        for &i in &group {
            if Some(i) == unknown_winner {
                moves[i].done_for_group(seen, to.clone());
            } else if Some(i) == winner {
                moves[i].done(seen);
            } else {
                moves[i].state = PlatformActivityState::Failed;
                moves[i].can_land = false;
            }
            if unknown_winner.is_some() && present.contains(&i) {
                moves[i].unattributed = true;
            }
            if !seen.strict && moves[i].state == PlatformActivityState::Done {
                moves[i].debit_unknown();
            }
        }
        changed.extend(group);
    }
    changed
}

/// address (bech32m) → credits.
pub(crate) type Snapshot = BTreeMap<String, u64>;

/// The last read's balances and its proof height.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Baseline {
    pub(crate) height: u64,
    pub(crate) balances: Snapshot,
    /// Written by a build that spends every fall it reads. An earlier one drops
    /// this with each read it stores, and may leave a fall it read as unread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) falls_read: bool,
}

/// How far below the last read a read of the same chain cannot be: the SDK
/// refuses a proof whose block is more than 31 minutes old (rs-sdk `sdk.rs`,
/// `DEFAULT_METADATA_TIME_TOLERANCE_MS`), fewer blocks than these.
const RESTART_BLOCKS: u64 = 2_000;

/// [`MoveRecord::seen_at`] of a move done on a test network before it was
/// started over.
const OLD_CHAIN: u64 = u64::MAX;

/// Whether `seen`, after a read at the height `last`, can only be of a test
/// network that was started over: verified, far below it, with a nonce a done move
/// used free again. Mainnet never is. A chain that has grown to near the old height
/// is not told from the old one.
fn restarted(network: Network, last: u64, moves: &[MoveRecord], seen: &Seen) -> bool {
    network != Network::Mainnet
        && seen.strict
        && seen.height.saturating_add(RESTART_BLOCKS) < last
        && behind(moves, seen).is_err()
}

/// Whether `moves` hold one of a test network before it was [`started_over`] that
/// took `nonce` of `address`. One that does was recorded here, so what this wallet
/// planned on its successor was too.
fn took_on_old_chain(moves: &[MoveRecord], address: &str, nonce: u32) -> bool {
    (moves.iter())
        .filter(|m| m.on_old_chain())
        .flat_map(|m| &m.inputs)
        .any(|i| i.address == address && i.nonce == nonce)
}

/// Whether the network was [`restarted`] since the baseline: `seen` says so, and
/// so does a second read, of another node.
async fn started_over(
    session: &NetworkSession,
    net: &impl MoveNet,
    wallet: WalletId,
    (store, moves): (&Store, &[MoveRecord]),
    (pool, seen): (&BTreeMap<PlatformAddress, DerivationPath>, &Seen),
) -> Result<bool, PlatformError> {
    let network = session.vault.network();
    if network == Network::Mainnet {
        return Ok(false);
    }
    let Some(last) = store.baseline().await?.map(|b| b.height) else {
        return Ok(false);
    };
    if !restarted(network, last, moves, seen) {
        return Ok(false);
    }
    let again = read(session, net, wallet, covered(pool, moves), None).await;
    Ok(again.is_ok_and(|again| restarted(network, last, moves, &again)))
}

/// How long after a move an address waits for a pending fund, or a proof
/// that shows an applied one, before what came there ahead of the move is
/// listed: a fund whose lock is lost may stay pending.
const FUND_WAIT_SECS: u64 = 24 * 60 * 60;

/// How long after a read left open whether it shows an applied fund a later
/// one is sure to, by the clock the SDK reads too: it refuses a proof whose
/// block time is more than 31 minutes from that clock (rs-sdk `sdk.rs:195`
/// at the pin, `DEFAULT_METADATA_TIME_TOLERANCE_MS`, private;
/// `the_sdk_refuses_a_read_behind_a_fund_once_it_is_not_waited_for` fails if
/// it grows), and that one way before the first read and the other after it.
pub(crate) const PROOF_WAIT_SECS: u64 = 2 * 31 * 60;

/// What done moves took of an address, still to be read: added back to its
/// balance, what came there since the baseline is left (module doc, Activity).
#[derive(Debug)]
struct Fall {
    /// The first move's nonce and the balance it was planned on.
    first: (u32, u64),
    /// When the first one was made.
    at: u64,
    /// The least they took, which the balances prove, and the most, with
    /// the fee each unproved one may have taken.
    least: u64,
    most: u64,
    /// The most with no more than the fees planned: what is beyond may also be
    /// a fund the first was planned on.
    planned: u64,
    /// One's answer never came and no balance shows its fee: its nonces are
    /// taken, no more is known. Another device may have taken them, and a create
    /// may have failed in its block, its fee alone taken (F10).
    open: bool,
}

impl Fall {
    /// Whether the fall of `m` is added back to `address`. A group's is not: its
    /// own is not told from what arrived; nor is that of a listed address whose
    /// move an earlier build settled ([`FALL_RULE`]).
    fn counts(m: &MoveRecord, address: &str, seen: &Seen, baseline: Option<&Baseline>) -> bool {
        m.group.is_none()
            && m.reached(seen)
            && (m.rule >= FALL_RULE || listed(baseline, address).is_none())
    }

    /// The falls `seen` shows that are still to be read, by address.
    fn to_read(
        moves: &[MoveRecord],
        seen: &Seen,
        baseline: Option<&Baseline>,
    ) -> BTreeMap<String, Self> {
        let mut falls: BTreeMap<String, Self> = BTreeMap::new();
        for m in moves {
            let kept = m.credits.saturating_sub(m.given());
            // An answer of before a test network was started over says nothing.
            let known = m.answered && m.inputs.iter().all(|i| i.before > 0);
            let open = m.fee_taken.is_none() && !known;
            for i in (m.inputs.iter())
                .filter(|i| i.unseen > 0 && Self::counts(m, &i.address, seen, baseline))
            {
                let (least, most) = match m.fee_taken {
                    None if i.fee_source => (i.credits, i.unseen.max(i.credits + kept)),
                    _ => (i.unseen, i.unseen),
                };
                let least = if open { 0 } else { least };
                let planned = most.min(i.credits + kept);
                let first = (i.nonce, i.before);
                (falls.entry(i.address.clone()))
                    .and_modify(|f| {
                        f.first = f.first.min(first);
                        f.at = f.at.min(m.at);
                        f.least += least;
                        f.most += most;
                        f.planned += planned;
                        f.open |= open;
                    })
                    .or_insert(Self {
                        first,
                        at: m.at,
                        least,
                        most,
                        planned,
                        open,
                    });
            }
        }
        falls
    }

    /// The fall the balances show of an address that holds `is`, `arrived` of
    /// it applied funds', `off` by what at most, if the moves can have taken it.
    fn shown(&self, is: u64, arrived: u64, off: u64) -> Option<u64> {
        if self.first.1 == 0 {
            return None;
        }
        let most = if arrived > 0 { self.planned } else { self.most };
        let can = self.least.saturating_sub(off)..=most.saturating_add(off);
        (self.first.1.saturating_add(arrived).checked_sub(is)).filter(|shown| can.contains(shown))
    }

    /// What the address, listed with `had`, would hold without the moves: the
    /// fall added back is [`Self::shown`], else the least they took, a rise then
    /// short by what the estimates are off by, so that no more is listed than
    /// arrived. With funds and a fee not proved, or funds not told `apart` from
    /// what their estimates may be off by, it is the least too: the balance before
    /// may have had them already, and the range would fit both. Of a fall
    /// beyond the most they took, with no fund in it, the rest is not theirs. An
    /// open one is taken for what leads back to the balance the first was planned
    /// on, which may have had the funds already. What was listed since is not in
    /// that balance: what they can have taken of it is theirs too.
    fn undone(&self, is: u64, had: u64, (arrived, off, apart): (u64, u64, bool)) -> u64 {
        let all = is.saturating_add(self.most);
        let least = is.saturating_add(self.least);
        let short = |undone: u64| match undone > had {
            true => undone.saturating_sub(off).max(had + 1),
            false => undone,
        };
        let exact = arrived == 0 || (self.least == self.most && apart);
        let undone = if self.open {
            short(self.first.1.clamp(least, all))
        } else if let Some(shown) = self.shown(is, arrived, off).filter(|_| exact) {
            is.saturating_add(shown)
        } else if arrived == 0 && self.first.1.saturating_sub(is) > self.most {
            all
        } else {
            short(least)
        };
        undone.max(had.saturating_add(arrived).min(all))
    }

    /// Whether the balances leave open that the proof is behind one of the
    /// `applied` funds: they don't fit with all of them, or do without one. An
    /// open fall fits with too much to tell.
    fn doubts(&self, is: u64, applied: &[&FundRecord]) -> bool {
        if self.open {
            return !applied.is_empty();
        }
        let (arrived, off) = (applied.iter().map(|f| f.unseen).sum::<u64>(), off(applied));
        let fits = |arrived| self.shown(is, arrived, off).is_some();
        (applied.iter()).any(|f| !fits(arrived) || fits(arrived - f.unseen))
    }
}

/// What `baseline` lists for `address`.
fn listed(baseline: Option<&Baseline>, address: &str) -> Option<u64> {
    baseline.and_then(|b| b.balances.get(address)).copied()
}

/// What the estimates among `applied` are off by at most: the fee each
/// assumes.
fn off(applied: &[&FundRecord]) -> u64 {
    (applied.iter().filter(|f| f.estimated))
        .map(|f| (f.duffs.saturating_mul(CREDITS_PER_DUFF)).saturating_sub(f.credits))
        .sum()
}

/// The funds of `funds` applied to `address` whose rise is still to be read.
fn applied_to<'a>(funds: &'a [FundRecord], address: &str) -> Vec<&'a FundRecord> {
    (funds.iter())
        .filter(|f| f.address == address && f.unseen > 0)
        .collect()
}

/// What this session knows of an applied fund, by txid.
#[derive(Debug, Default)]
pub(crate) struct AppliedHere {
    /// This session proved its apply.
    proved: bool,
    /// The height and the time of the first read that left open whether its
    /// proof is behind the fund.
    first: Option<(u64, u64)>,
}

pub(crate) type FundsApplied = Arc<Mutex<HashMap<String, AppliedHere>>>;

/// The change rows from `before` (`None`: no read yet) to `now`, read at
/// `height`, and the snapshot to store. `held` (a pending move's inputs, an
/// address a fund's apply pays while it runs) is not compared and keeps its
/// stored value; `unseen` (address → a done move's fall still to read)
/// absorbs the first fall of its address and is then spent, `arriving`
/// (address → an applied fund's credits still to read) the first rise,
/// and `expecting` (address → what pending funds may still add) any rise,
/// as far as it reaches, keeping the rest.
pub(crate) fn changes(
    before: Option<&Snapshot>,
    now: &Snapshot,
    held: &BTreeSet<String>,
    unseen: &mut BTreeMap<String, u64>,
    arriving: &mut BTreeMap<String, u64>,
    expecting: &mut BTreeMap<String, u64>,
    (at, height): (u64, u64),
) -> (Vec<PlatformActivity>, Snapshot) {
    let empty = Snapshot::new();
    let before_map = before.unwrap_or(&empty);
    let mut rows = Vec::new();
    let mut next = Snapshot::new();
    let addresses: BTreeSet<&String> = before_map.keys().chain(now.keys()).collect();
    for address in addresses {
        let (was, is) = (
            before_map.get(address).copied().unwrap_or(0),
            now.get(address).copied().unwrap_or(0),
        );
        if held.contains(address) {
            if let Some(&was) = before_map.get(address) {
                next.insert(address.clone(), was);
            }
            continue;
        }
        if is > 0 {
            next.insert(address.clone(), is);
        }
        let row = |kind, credits| PlatformActivity {
            id: format!("seen-{height}-{address}"),
            kind,
            state: PlatformActivityState::Done,
            pending_dispatch: None,
            credits,
            address: Some(address.clone()),
            to: None,
            expected_duffs: None,
            fee_credits: None,
            at,
            may_land: false,
            estimated: false,
            contact: None,
            unattributed: false,
            cancels: None,
            top_up: None,
        };
        if is > was {
            let rose = is - was;
            let applied = arriving.get_mut(address).map_or(0, std::mem::take);
            let left = rose.saturating_sub(applied);
            let pending = expecting.get_mut(address).map_or(0, |e| {
                let n = (*e).min(left);
                *e -= n;
                n
            });
            if left > pending {
                rows.push(row(PlatformActivityKind::Incoming, left - pending));
            }
        } else if was > is {
            let fell = was - is;
            let ours = unseen.get_mut(address).map_or(0, std::mem::take);
            if fell > ours {
                rows.push(row(PlatformActivityKind::Outgoing, fell - ours));
            }
        }
    }
    (rows, next)
}

/// The fee a transfer's fee source keeps, as a multiple of dpp's static
/// estimate: platform-wallet's own safety band for a transfer's fee
/// (`REDUCE_OUTPUT_FEE_SAFETY_MULTIPLE`, `transfer.rs:426` at the pin), as
/// Platform's metered fee may exceed the estimate (platform#3040).
pub(crate) const TRANSFER_FEE_BAND: u64 = 3;

/// The address rules of one transition kind at one protocol version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The least an input may take (dpp `address_funds.min_input_amount`).
    pub(crate) min_input: u64,
    /// The most inputs one transition has.
    pub(crate) max_inputs: usize,
    /// The least and the most one transition takes: a withdrawal's
    /// [`withdrawal::address_range`]; a transfer's output minimum, no most.
    pub(crate) min: u64,
    pub(crate) max: u64,
    /// dpp's minimum fee: `fee_base + fee_per_input × inputs`, no change
    /// output (`AddressCreditWithdrawalTransition::estimate_min_fee`; a
    /// transfer's `AddressFundsTransferTransition::estimate_min_fee` with
    /// one output, the output's cost being the base).
    pub(crate) fee_base: u64,
    pub(crate) fee_per_input: u64,
    /// What the fee source keeps, as a multiple of the estimate: 1 for a
    /// withdrawal, [`TRANSFER_FEE_BAND`] for a transfer.
    pub(crate) band: u64,
    /// A bound on the fee Platform meters, `(base, per input)`, which the
    /// fee source keeps at least: a withdrawal's (#467), a transfer's and a
    /// top-up's, as the band alone is below what Platform meters.
    pub(crate) metered: (u64, u64),
    /// The fee bound a grant covers, `(base, per input)` (#2276): a
    /// transfer's and a top-up's ([`credit_costs::transfer_metered_bound`],
    /// [`credit_costs::top_up_metered_bound`]); a withdrawal's and a
    /// shield's is `metered`, which their fee source keeps.
    pub(crate) bound: (u64, u64),
}

impl Limits {
    /// An address credit withdrawal's ("Move to Dash wallet").
    pub(crate) fn at(version: &PlatformVersion) -> Result<Self, PlatformError> {
        let (min, max) = withdrawal::address_range(version)?;
        let funds = &version.dpp.state_transitions;
        let fees = &version.fee_version.state_transition_min_fees;
        Ok(Self {
            min_input: funds.address_funds.min_input_amount,
            max_inputs: funds.max_address_inputs as usize,
            min,
            max,
            fee_base: fees.address_credit_withdrawal,
            fee_per_input: fees.address_funds_transfer_input_cost,
            band: 1,
            metered: address_withdrawal_metered_bound(version)?,
            bound: address_withdrawal_metered_bound(version)?,
        })
    }

    /// A contact payout's (C-funding P8): a withdrawal's, its fee source
    /// keeping [`TRANSFER_FEE_BAND`] times the estimate.
    pub(crate) fn to_contact_at(version: &PlatformVersion) -> Result<Self, PlatformError> {
        Ok(Self {
            band: TRANSFER_FEE_BAND,
            ..Self::at(version)?
        })
    }

    /// An address funds transfer's with one output (a Platform send).
    pub(crate) fn transfer_at(version: &PlatformVersion) -> Self {
        let funds = &version.dpp.state_transitions;
        let fees = &version.fee_version.state_transition_min_fees;
        Self {
            min_input: funds.address_funds.min_input_amount,
            max_inputs: funds.max_address_inputs as usize,
            min: (funds.address_funds.min_output_amount).max(funds.address_funds.min_input_amount),
            max: u64::MAX,
            fee_base: fees.address_funds_transfer_output_cost,
            fee_per_input: fees.address_funds_transfer_input_cost,
            band: TRANSFER_FEE_BAND,
            metered: credit_costs::transfer_metered_bound(version),
            bound: credit_costs::transfer_metered_bound(version),
        }
    }

    /// An identity top-up from addresses' (C-routes C3-3): dpp's
    /// `calculate_min_required_fee` is the top-up's base cost and the
    /// per-input cost (no output), input 0 keeps [`TRANSFER_FEE_BAND`]
    /// times it and at least the top-up's metered bound, every claim is at
    /// least the input minimum and they total at least
    /// `min_identity_funding_amount`.
    pub(crate) fn top_up_at(version: &PlatformVersion) -> Self {
        let funds = &version.dpp.state_transitions;
        let fees = &version.fee_version.state_transition_min_fees;
        Self {
            min_input: funds.address_funds.min_input_amount,
            max_inputs: funds.max_address_inputs as usize,
            min: (funds.address_funds.min_identity_funding_amount).max(1),
            max: u64::MAX,
            fee_base: fees.identity_topup_base_cost,
            fee_per_input: fees.address_funds_transfer_input_cost,
            band: TRANSFER_FEE_BAND,
            metered: credit_costs::top_up_metered_bound(version),
            bound: credit_costs::top_up_metered_bound(version),
        }
    }

    /// A shield from addresses' (C-routes C1-4, C1-11): the flat shielded
    /// fee of a one-output bundle is the estimate, whatever the inputs;
    /// input 0 keeps platform-wallet's shield reserve unclaimed, as Platform
    /// takes the fee it meters from what input 0 keeps; the amount is at
    /// least 1 and every claim at least the input minimum.
    pub(crate) fn shield_at(version: &PlatformVersion) -> Result<Self, PlatformError> {
        let fee = shielded_pool::platform_shield_fee(version)?;
        let reserve = platform_wallet::shield_fee_reserve_credits(version)?;
        let funds = &version.dpp.state_transitions;
        Ok(Self {
            min_input: funds.address_funds.min_input_amount,
            max_inputs: funds.max_address_inputs as usize,
            min: 1,
            max: u64::MAX,
            fee_base: fee,
            fee_per_input: 0,
            band: 1,
            metered: (reserve, 0),
            bound: (reserve, 0),
        })
    }

    /// dpp's static estimate for `inputs`.
    pub(crate) fn fee(&self, inputs: usize) -> u64 {
        (self.fee_per_input.saturating_mul(inputs as u64)).saturating_add(self.fee_base)
    }

    /// What the fee source keeps for the fee of `inputs`: the band, and at
    /// least the metered bound (#467).
    pub(crate) fn keep(&self, inputs: usize) -> u64 {
        let metered = credit_costs::metered_for(self.metered, inputs);
        self.fee(inputs).saturating_mul(self.band).max(metered)
    }

    /// A bound on the fee Platform meters for `inputs` (#2276), never below
    /// dpp's estimate: what the grant of a transfer or a top-up covers for
    /// its fee. Platform takes only the fee it meters, from what the fee
    /// source keeps when the transition executes (a deposit after signing
    /// included), so while the bound holds the debit stays within the
    /// claims and it, whatever the fee source holds.
    pub(crate) fn fee_bound(&self, inputs: usize) -> u64 {
        credit_costs::metered_for(self.bound, inputs).max(self.fee(inputs))
    }
}

/// What a move takes: each input's amount, the fee source, the fee estimate,
/// and the reserve kept by the fee source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) inputs: BTreeMap<PlatformAddress, u64>,
    pub(crate) fee_source: PlatformAddress,
    pub(crate) fee: u64,
    /// What the grant covers for the fee. A withdrawal's fee source keeps
    /// `Limits::keep(inputs.len())`, and this is that. A transfer of a set
    /// amount and a top-up cover `Limits::fee_bound` of their inputs
    /// (#2276). A transfer whose output pays the fee covers none.
    pub(crate) reserve: u64,
    /// The one output pays the fee (a transfer's Max).
    pub(crate) fee_from_output: bool,
}

impl Plan {
    /// What the inputs give: what reaches Core (before the asset unlock's
    /// own fee), or a transfer's output.
    pub(crate) fn credits(&self) -> u64 {
        self.inputs.values().sum()
    }

    /// The planned debit: what the inputs give plus the fee reserve that
    /// the fee source keeps.
    pub(crate) fn may_lose(&self) -> u64 {
        self.credits().saturating_add(self.reserve)
    }

    /// Whether `other` takes its fee as this plan does: from the output
    /// for both, or from the same fee source giving the same amount. Its
    /// other inputs may differ: the grant still caps the debit, and Confirm
    /// names only the fee source.
    fn takes_fee_as(&self, other: &Plan) -> bool {
        self.fee_from_output == other.fee_from_output
            && (self.fee_from_output
                || (self.fee_source == other.fee_source
                    && self.inputs.get(&self.fee_source) == other.inputs.get(&other.fee_source)))
    }

    /// Whether `other` comes to what this plan showed: what is given, the
    /// most it may take and the fee. Which addresses give it is no figure of
    /// a review.
    fn comes_to(&self, other: &Plan) -> bool {
        let shown = |p: &Plan| (p.credits(), p.may_lose(), p.fee);
        shown(self) == shown(other)
    }

    fn fee_strategy(&self) -> AddressFundsFeeStrategy {
        if self.fee_from_output {
            return vec![AddressFundsFeeStrategyStep::ReduceOutput(0)];
        }
        let index = (self.inputs.keys()).position(|a| *a == self.fee_source);
        let index = index.and_then(|i| u16::try_from(i).ok()).unwrap_or(0);
        vec![AddressFundsFeeStrategyStep::DeductFromInput(index)]
    }
}

/// Why no plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// `platform.insufficient_credits`.
    Short { needed: u64, available: u64 },
    /// `credits.withdrawal_out_of_range`.
    OutOfRange,
}

impl Refused {
    fn error(self, kind: MoveKind, limits: &Limits) -> CreditsError {
        match (self, kind) {
            (Refused::Short { needed, available }, _) => {
                PlatformError::InsufficientCredits { needed, available }.into()
            }
            (Refused::OutOfRange, MoveKind::ToCore | MoveKind::ToContact) => {
                CreditsError::WithdrawalOutOfRange {
                    min: limits.min,
                    max: limits.max,
                }
            }
            (
                Refused::OutOfRange,
                MoveKind::Transfer
                | MoveKind::ToIdentity
                | MoveKind::Register
                | MoveKind::ToShielded,
            ) => CreditsError::SendOutOfRange { min: limits.min },
        }
    }
}

/// The plan for `amount` over the proved `balances` (module doc; as
/// platform-wallet's own plan: inputs of at least the input minimum, at most
/// `max_inputs`, the largest the fee source keeping the estimate). `All`
/// moves every such input, less the fee, at most [`Limits::max`] (a second
/// move takes the rest); an amount takes the fee source first, then the
/// largest, and a last input below the minimum borrows from the one before.
pub(crate) fn plan(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
) -> Result<Plan, Refused> {
    let (candidates, available) = candidates(balances, limits);
    // One address must hold the least withdrawal and its one-input fee.
    let least = least(limits, available);
    let Some(&source) = candidates.first() else {
        return Err(least);
    };
    let want = match amount {
        WithdrawAmount::All | WithdrawAmount::QuotedAll { .. } => {
            let all = (candidates.iter().map(|(_, c)| *c).sum::<u64>())
                .saturating_sub(limits.keep(candidates.len()));
            if all < limits.min {
                return Err(least);
            }
            all.min(limits.max)
        }
        WithdrawAmount::Credits { credits } => {
            if credits < limits.min || credits > limits.max {
                return Err(Refused::OutOfRange);
            }
            credits
        }
    };
    plan_from(&candidates, source, want, limits, available)
}

/// The addresses a plan may take from (at least the input minimum, the
/// largest first, at most `max_inputs`) and what all of them hold.
fn candidates(
    balances: &BTreeMap<PlatformAddress, u64>,
    limits: &Limits,
) -> (Vec<(PlatformAddress, u64)>, u64) {
    let available: u64 = balances.values().sum();
    let mut candidates: Vec<(PlatformAddress, u64)> = (balances.iter())
        .filter(|(_, c)| **c >= limits.min_input)
        .map(|(a, c)| (*a, *c))
        .collect();
    candidates.sort_by_key(|(a, c)| (std::cmp::Reverse(*c), *a));
    candidates.truncate(limits.max_inputs.max(1));
    (candidates, available)
}

fn least(limits: &Limits, available: u64) -> Refused {
    Refused::Short {
        needed: limits.min.saturating_add(limits.keep(1)),
        available,
    }
}

/// [`plan`] of `want` with `source` (one of `candidates`) as the fee
/// source: it gives first, keeping the fee's reserve; the others give the
/// rest, the largest first; a last input below the minimum borrows from
/// the one before.
fn plan_from(
    candidates: &[(PlatformAddress, u64)],
    (source, top): (PlatformAddress, u64),
    want: u64,
    limits: &Limits,
    available: u64,
) -> Result<Plan, Refused> {
    let others: Vec<_> = (candidates.iter()).filter(|(a, _)| *a != source).collect();
    let mut count = 1;
    for _ in 0..=candidates.len() {
        let keep = limits.keep(count);
        let first = top.saturating_sub(keep).min(want);
        if first < limits.min_input {
            return Err(least(limits, available));
        }
        let mut taken = vec![(source, first)];
        let mut left = want - first;
        for &&(address, credits) in &others {
            if left == 0 {
                break;
            }
            let take = credits.min(left);
            taken.push((address, take));
            left -= take;
        }
        if left > 0 {
            return Err(Refused::Short {
                needed: want.saturating_add(keep),
                available,
            });
        }
        if taken.len() != count {
            // More inputs, a larger fee: again with that many.
            count = taken.len();
            continue;
        }
        if let [.., before, last] = taken.as_mut_slice()
            && last.1 < limits.min_input
        {
            let short = limits.min_input - last.1;
            if before.1 < limits.min_input.saturating_add(short) {
                return Err(Refused::OutOfRange);
            }
            before.1 -= short;
            last.1 = limits.min_input;
        }
        return Ok(Plan {
            inputs: taken.into_iter().collect(),
            fee_source: source,
            fee: limits.fee(count),
            reserve: keep,
            fee_from_output: false,
        });
    }
    Err(Refused::OutOfRange)
}

/// A Platform send's plan (`limits`: [`Limits::transfer_at`]).
///
/// An amount is [`plan`]'s with the fee source chosen to bound the fee:
/// `DeductFromInput` takes Platform's metered fee from what the fee source
/// keeps (dpp `deduct_fee_from_inputs_and_outputs/v0/mod.rs:38-49`), so of
/// the addresses that can keep [`Limits::keep`] the plan takes the one left
/// with the least, and [`Plan::reserve`] is the transfer's fee bound
/// ([`Limits::fee_bound`], #2276). It is refused only when no address can
/// carry the amount and what it keeps.
///
/// `All` (Max) moves every input `plan` would take, in full, to the one
/// output, which pays the fee (`ReduceOutput`): the inputs give exactly
/// their balances, and the fee comes out of the output, as much as it
/// meters. The output must carry [`Limits::keep`]. Dust below the input
/// minimum, and inputs past the most one transition takes, stay (a second Max takes
/// the rest).
pub(crate) fn transfer_plan(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
) -> Result<Plan, Refused> {
    let (candidates, available) = candidates(balances, limits);
    if let WithdrawAmount::Credits { credits } = amount {
        let bounded = |mut p: Plan| {
            let held = balances.get(&p.fee_source).copied().unwrap_or(0);
            p.reserve = held.saturating_sub(p.inputs.get(&p.fee_source).copied().unwrap_or(0));
            p
        };
        // The largest fee source's plan decides whether it goes at all.
        let mut best = bounded(plan(balances, amount, limits)?);
        for &source in candidates.iter().skip(1) {
            if let Ok(p) = plan_from(&candidates, source, credits, limits, available) {
                let p = bounded(p);
                if (p.reserve, p.inputs.len()) < (best.reserve, best.inputs.len()) {
                    best = p;
                }
            }
        }
        best.reserve = limits.fee_bound(best.inputs.len());
        return Ok(best);
    }
    let keep = limits.keep(candidates.len().max(1));
    let total: u64 = candidates.iter().map(|(_, c)| *c).sum();
    let Some(&(source, _)) = candidates.first() else {
        return Err(Refused::Short {
            needed: limits.min.saturating_add(limits.keep(1)),
            available,
        });
    };
    if total < limits.min.saturating_add(keep) {
        return Err(Refused::Short {
            needed: limits.min.saturating_add(keep),
            available,
        });
    }
    Ok(Plan {
        fee: limits.fee(candidates.len()),
        inputs: candidates.into_iter().collect(),
        fee_source: source,
        reserve: 0,
        fee_from_output: true,
    })
}

/// A top-up's plan (`limits`: [`Limits::top_up_at`]; C-routes C3-3): the
/// input-0 planner (C1-4), input 0 keeping [`Limits::keep`] of the plan's
/// inputs unclaimed, the claims totalling the amount (a short last claim
/// borrows from the one before). The reserve grows with the inputs, so it plans
/// again with the count a plan took until that count holds. An amount no
/// such plan pays is taken from the largest address alone when that holds
/// it and the reserve: smaller addresses ordered before it never refuse it.
pub(crate) fn top_up_plan(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
) -> Result<Plan, CreditsError> {
    top_up_plan_from(balances, amount, limits, 1).or_else(|refused| {
        let largest = balances.iter().max_by_key(|(_, credits)| **credits);
        let alone = largest.map(|(a, c)| BTreeMap::from([(*a, *c)]));
        match (amount, alone) {
            (WithdrawAmount::Credits { .. }, Some(alone)) => {
                top_up_plan_from(&alone, amount, limits, 1).map_err(|_| refused)
            }
            _ => Err(refused),
        }
    })
}

/// The plan of `amount` that takes its fee as `quoted` does, when one
/// exists: a Max over several inputs keeps their band on input 0, and the
/// same total as an amount fits fewer inputs with a smaller band, so it is
/// planned again at each larger band. `None`: none claims input 0 as
/// quoted.
fn top_up_plan_as(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
    quoted: &Plan,
) -> Option<Plan> {
    (2..=limits.max_inputs)
        .filter_map(|count| top_up_plan_from(balances, amount, limits, count).ok())
        .find(|planned| quoted.takes_fee_as(planned))
}

/// [`top_up_plan`] with input 0 keeping at least the band for `count`
/// inputs.
fn top_up_plan_from(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
    mut count: usize,
) -> Result<Plan, CreditsError> {
    loop {
        let rules = Input0Rules {
            reserve: limits.keep(count),
            min_input: limits.min_input,
            max_inputs: limits.max_inputs,
            min_claim_0: limits.min_input,
            min_total: limits.min,
            exact: true,
        };
        let planned = input0::plan(balances, amount, &rules).map_err(input0_refusal)?;
        let taken = planned.inputs.len();
        if taken > count {
            count = taken;
            continue;
        }
        // `DeductFromInput(0)` takes the fee Platform meters from what
        // input 0 keeps: the grant covers the fee bound (#2276).
        let (source, _) = planned.input_0();
        return Ok(Plan {
            fee_source: source,
            fee: limits.fee(taken),
            reserve: limits.fee_bound(taken),
            inputs: planned.inputs,
            fee_from_output: false,
        });
    }
}

/// A shield's plan (`limits`: [`Limits::shield_at`]; C-routes C1-4): the
/// input-0 planner with the shield's reserve, the claims totalling the
/// note's value. The transition claims the flat fee on input 0 besides
/// ([`shield_claims`]); Platform debits only the value and the fee it
/// meters, which it takes from what input 0 keeps. So the plan's fee is
/// the flat fee, the estimate, and its reserve that and the shield
/// reserve: what input 0 keeps that the fee may take, as the quote's
/// grant covers it.
pub(crate) fn shield_plan(
    balances: &BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
) -> Result<Plan, CreditsError> {
    let fee = limits.fee(1);
    let rules = Input0Rules {
        reserve: limits.keep(1),
        min_input: limits.min_input,
        max_inputs: limits.max_inputs,
        min_claim_0: limits.min_input.saturating_sub(fee).max(limits.min),
        min_total: limits.min,
        exact: true,
    };
    let planned = input0::plan(balances, amount, &rules).map_err(input0_refusal)?;
    let (source, _) = planned.input_0();
    Ok(Plan {
        inputs: planned.inputs,
        fee_source: source,
        fee,
        reserve: fee.saturating_add(rules.reserve),
        fee_from_output: false,
    })
}

/// What a shield of `inputs` (each at its nonce, claiming its share)
/// signs: input 0, the fee source, also claims the flat fee `fee`, so the
/// claims cover the value and that fee as Platform's structure check
/// requires.
pub(crate) fn shield_claims(
    mut inputs: BTreeMap<PlatformAddress, (u32, u64)>,
    fee: u64,
) -> BTreeMap<PlatformAddress, (u32, u64)> {
    if let Some(mut first) = inputs.first_entry() {
        let (_, claim) = first.get_mut();
        *claim = claim.saturating_add(fee);
    }
    inputs
}

/// A top-up that may stay held (C3-9) is released only by a "Move to Dash
/// wallet" of exactly its inputs at its nonces: one the inputs' balances
/// must be able to pay, else the top-up is refused before anything is
/// recorded, so no hold is left without a way out.
fn exit_possible(
    planned: &Plan,
    balances: &BTreeMap<PlatformAddress, u64>,
    version: &PlatformVersion,
) -> Result<(), CreditsError> {
    let exit = Limits::at(version)?;
    let inputs: BTreeMap<PlatformAddress, u64> = (planned.inputs.keys())
        .filter_map(|a| Some((*a, *balances.get(a)?)))
        .collect();
    match plan(&inputs, WithdrawAmount::All, &exit) {
        Ok(p) if p.inputs.len() == planned.inputs.len() => Ok(()),
        _ => Err(PlatformError::InsufficientCredits {
            needed: exit.min.saturating_add(exit.keep(planned.inputs.len())),
            available: inputs.values().sum(),
        }
        .into()),
    }
}

/// A read behind one this wallet already settled on: an input's nonce
/// below one a done record signed. Planning on it would sign a nonce
/// Platform already took, and the next read would show it "reached". A move
/// of an [`OLD_CHAIN`] says nothing of this one's nonces.
fn behind(moves: &[MoveRecord], seen: &Seen) -> Result<(), PlatformError> {
    let stale = (moves.iter())
        .filter(|m| m.state == PlatformActivityState::Done && !m.on_old_chain())
        .flat_map(|m| &m.inputs)
        .any(|i| seen.nonce(&i.address).is_some_and(|n| n < i.nonce));
    if stale {
        return Err(PlatformError::Unavailable);
    }
    Ok(())
}

/// A payment to a contact is planned on balances verified as its payee is: its
/// fee is what they fall by.
fn payout_verified(seen: &Seen) -> Result<(), PlatformError> {
    if seen.strict {
        return Ok(());
    }
    Err(Refusal::Unverified.platform())
}

/// An input-0 plan's refusal as the quote returns it.
fn input0_refusal(refused: Input0Refused) -> CreditsError {
    match refused {
        Input0Refused::Short { needed, available } => {
            PlatformError::InsufficientCredits { needed, available }.into()
        }
        Input0Refused::ClaimBelow { min } | Input0Refused::TotalBelow { min } => {
            CreditsError::SendOutOfRange { min }
        }
    }
}

/// What `balances` (credits) can move: an `All` plan's withdrawal, 0 when
/// none (a remainder below the least withdrawal and its fee, or dust below
/// the input minimum, stays where it is).
pub(crate) fn movable(balances: &BTreeMap<PlatformAddress, u64>, limits: &Limits) -> u64 {
    plan(balances, WithdrawAmount::All, limits).map_or(0, |p| p.credits())
}

/// Platform's structure check of the transition a move will sign, built
/// by dpp's builder at the version the move signs at, with placeholder
/// witnesses, before anything is signed or redeemed. The signed call builds
/// and checks at that same version ([`address_transitions`], #793), so a
/// version the SDK learns in between refuses nothing after the signature,
/// where a refusal reads exactly as a node's and settles nothing (#471). A
/// consensus refusal is [`refused`]; `network` is the proved network
/// protocol version, if one was read.
async fn pre_check(
    target: Target<'_>,
    inputs: &BTreeMap<PlatformAddress, (u32, u64)>,
    (script, credits): (Option<&CoreScript>, u64),
    fee_strategy: AddressFundsFeeStrategy,
    version: &PlatformVersion,
    network: Option<u32>,
) -> Result<(), CreditsError> {
    let refusal = |e: dpp::ProtocolError| refused(e, target.kind(), version, network);
    let probe = withdrawal::p2pkh_probe();
    let spend = match target {
        Target::Platform(to, _) | Target::Cancel(to) => Spend::Transfer(to, credits),
        Target::Core(..) | Target::Contact => Spend::Withdrawal(script.unwrap_or(&probe)),
        Target::Identity(identity) => Spend::TopUp(identity),
        Target::Shielded(_) => {
            return Err(PlatformError::Internal {
                detail: "a shield's bundle is proved, not pre-checked".into(),
            }
            .into());
        }
    };
    let built =
        address_transitions::build(spend, inputs.clone(), fee_strategy, &Placeholder, version);
    let transition = built.await.map_err(refusal)?;
    address_transitions::check(&transition, version)
        .map_err(|e| check_refusal(e, target.kind(), version, network))
}

/// A structure check's error: a consensus refusal is [`refused`], anything
/// else maps as the SDK's error.
fn check_refusal(
    e: dash_sdk::dash_platform_queries::Error,
    kind: MoveKind,
    version: &PlatformVersion,
    network: Option<u32>,
) -> CreditsError {
    match e {
        dash_sdk::dash_platform_queries::Error::Protocol(e) => refused(e, kind, version, network),
        e => PlatformError::from(PlatformWalletError::Sdk(e.into())).into(),
    }
}

/// A pre-check's error. A structural consensus refusal is
/// `credits.rules_unsupported` when the proved network protocol version is
/// above both `version` and the latest this build knows, and
/// `credits.preflight_refused` otherwise, an unread version included. The
/// consensus error goes to the log with the transfer kind, never into the
/// error. Anything else maps as the SDK's error.
fn refused(
    e: dpp::ProtocolError,
    kind: MoveKind,
    version: &PlatformVersion,
    network: Option<u32>,
) -> CreditsError {
    let dpp::ProtocolError::ConsensusError(ce) = e else {
        return PlatformError::from(PlatformWalletError::Sdk(e.into())).into();
    };
    if !matches!(*ce, dpp::consensus::ConsensusError::BasicError(_)) {
        return PlatformError::from(PlatformWalletError::Sdk((*ce).into())).into();
    }
    let planned = version.protocol_version;
    let latest = PlatformVersion::latest().protocol_version;
    tracing::warn!(?kind, planned, ?network, error = ?ce, "Platform's structure pre-check refused the transfer; nothing was signed");
    if network.is_some_and(|v| v > planned.max(latest)) {
        CreditsError::RulesUnsupported
    } else {
        CreditsError::PreflightRefused
    }
}

/// address → `(nonce, credits)` (`None`: unknown to Platform), and the
/// proof's block height.
pub(crate) type Proved = (u64, BTreeMap<PlatformAddress, Option<(u32, u64)>>);

/// The network a move uses; tests script it.
pub(crate) trait MoveNet: Send + Sync {
    fn platform_tip(
        &self,
        session: &NetworkSession,
        tip: &super::TipBinding,
    ) -> impl Future<Output = Result<Option<String>, PlatformError>> + Send;
    /// The network's protocol version, as the SDK last proved it.
    fn version(&self) -> &'static PlatformVersion;
    /// [`Self::version`], asked of Platform once first when it is below
    /// address funds: the SDK can start below what the network runs until a
    /// proof raises it, so a gate read before any proof is not refused on that.
    fn sends_version(&self) -> impl Future<Output = &'static PlatformVersion> + Send {
        std::future::ready(self.version())
    }
    /// The nonces and balances of at most [`MAX_READ_ADDRESSES`] addresses,
    /// proved, with the proof's height.
    fn read(
        &self,
        addresses: BTreeSet<PlatformAddress>,
    ) -> impl Future<Output = Result<Proved, PlatformError>> + Send;
    /// Builds the withdrawal at `version` (the one the move was planned and
    /// pre-checked at, #793), checks it there, signs it with `signer` and
    /// broadcasts it; `Ok` once Platform answered with the addresses' state.
    fn withdraw(
        &self,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        script: CoreScript,
        fee_strategy: AddressFundsFeeStrategy,
        signing: (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> impl Future<Output = Result<(), PlatformWalletError>> + Send;
    /// The withdrawal document `id`: whether Platform holds it, and the
    /// proof's height (C-funding P8).
    fn withdrawal(
        &self,
        id: dpp::prelude::Identifier,
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;
    /// [`Self::withdraw`] of the transfer of `inputs` to the one output
    /// `to`.
    fn transfer(
        &self,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        to: (PlatformAddress, u64),
        fee_strategy: AddressFundsFeeStrategy,
        signing: (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> impl Future<Output = Result<(), PlatformWalletError>> + Send;
    /// [`Self::withdraw`] of the top-up of `identity` from `inputs` (dpp's
    /// construction at those nonces, the fee from input 0); `Ok` with the
    /// identity's balance Platform answered (shown, never evidence: the
    /// proof does not bind execution).
    fn top_up(
        &self,
        identity: &Identity,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        signing: (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> impl Future<Output = Result<u64, PlatformWalletError>> + Send;
    /// Whether the withdrawal document `id` exists, proved, with the
    /// proof's block height.
    fn withdrawal_document(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;
    /// Signs the create of `identity` (its keys, at identity `index`) from
    /// `inputs` at those nonces with both signers, the fee from input 0, and
    /// broadcasts it (rs-sdk's `put_with_address_funding`, C-funding F8);
    /// `Ok` with the proved identity's id: that result binds execution and
    /// the id is checked against the inputs (F10).
    fn register(
        &self,
        identity: &Identity,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        index: u32,
        signers: (&VaultIdentitySigner, &VaultPlatformAddressSigner),
    ) -> impl Future<Output = Result<Identifier, PlatformWalletError>> + Send;
    /// Whether identity `id` exists, proved, with the proof's block height.
    fn identity_exists(
        &self,
        id: Identifier,
    ) -> impl Future<Output = Result<(bool, u64), PlatformError>> + Send;
    /// dpp's shield of `credits` to the Orchard address `to` from the
    /// claims `inputs` at `version`, its bundle proved and its witnesses
    /// placeholders, past Platform's structure check there: nothing signed
    /// (#793). Its note is encrypted under no key of the wallet's, so only
    /// the account's scan sees it.
    fn prove_shield(
        &self,
        to: [u8; 43],
        credits: u64,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        version: &'static PlatformVersion,
    ) -> impl Future<Output = Result<StateTransition, dash_sdk::dash_platform_queries::Error>> + Send;
    /// [`Self::withdraw`] of `proved` (a [`Self::prove_shield`]), signed
    /// with `signer` over that bundle and broadcast; `Ok` once Platform
    /// answered (a snapshot of the inputs, not evidence of this shield).
    fn shield(
        &self,
        proved: StateTransition,
        signing: (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> impl Future<Output = Result<(), PlatformWalletError>> + Send;
}

/// The SDK and platform-wallet.
pub(crate) struct SdkMoves {
    pub(crate) sdk: Arc<dash_sdk::Sdk>,
    pub(crate) wallet: Arc<PlatformWallet>,
}

impl MoveNet for SdkMoves {
    async fn platform_tip(
        &self,
        session: &NetworkSession,
        tip: &super::TipBinding,
    ) -> Result<Option<String>, PlatformError> {
        let net = super::requests::SdkRequests(self.sdk.clone());
        Ok(tip.resolve(session, &net).await?.platform)
    }

    fn version(&self) -> &'static PlatformVersion {
        self.sdk.version()
    }

    async fn sends_version(&self) -> &'static PlatformVersion {
        use dpp::version::feature_initial_protocol_versions::ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION;
        if self.sdk.protocol_version_number() < ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION {
            super::protocol::refreshed(&self.sdk).await;
        }
        self.sdk.version()
    }

    async fn read(&self, addresses: BTreeSet<PlatformAddress>) -> Result<Proved, PlatformError> {
        let (infos, metadata) =
            AddressInfo::fetch_many_with_metadata(&self.sdk, addresses, None).await?;
        let infos = (infos.into_iter())
            .map(|(a, i)| (a, i.map(|i| (i.nonce, i.balance))))
            .collect();
        Ok((metadata.height, infos))
    }

    async fn withdraw(
        &self,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        script: CoreScript,
        fee_strategy: AddressFundsFeeStrategy,
        (signer, version): (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> Result<(), PlatformWalletError> {
        let sent = address_transitions::withdraw(
            &self.sdk,
            inputs,
            &script,
            fee_strategy,
            signer,
            version,
        );
        let (infos, height) = sent.await.map_err(promote_address_nonce_error_or_sdk)?;
        (self.wallet.platform())
            .reconcile_address_infos(&infos, height, "address withdrawal")
            .await;
        Ok(())
    }

    async fn withdrawal(&self, id: dpp::prelude::Identifier) -> Result<(bool, u64), PlatformError> {
        use dash_sdk::platform::Fetch;
        let query = withdrawal::withdrawal_query(&id)?;
        let (document, at) =
            dpp::document::Document::fetch_with_metadata(&self.sdk, query, None).await?;
        Ok((document.is_some(), at.height))
    }

    async fn transfer(
        &self,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        to: (PlatformAddress, u64),
        fee_strategy: AddressFundsFeeStrategy,
        (signer, version): (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> Result<(), PlatformWalletError> {
        let sent =
            address_transitions::transfer(&self.sdk, inputs, to, fee_strategy, signer, version);
        let (infos, height) = sent.await.map_err(promote_address_nonce_error_or_sdk)?;
        // The transfer's infos include recipients the wallet does not own:
        // the library's seam filters them out.
        (self.wallet.platform())
            .reconcile_address_infos(&infos, height, "address transfer")
            .await;
        Ok(())
    }

    async fn top_up(
        &self,
        identity: &Identity,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        (signer, version): (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> Result<u64, PlatformWalletError> {
        let sent = address_transitions::top_up(&self.sdk, identity, inputs, signer, version);
        sent.await.map_err(PlatformWalletError::Sdk)
    }

    async fn withdrawal_document(&self, id: Identifier) -> Result<(bool, u64), PlatformError> {
        use dash_sdk::platform::Fetch;
        let query = withdrawal::withdrawal_query(&id)?;
        let (document, at) =
            dpp::document::Document::fetch_with_metadata(&self.sdk, query, None).await?;
        Ok((document.is_some(), at.height))
    }

    async fn register(
        &self,
        identity: &Identity,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        index: u32,
        (identity_signer, signer): (&VaultIdentitySigner, &VaultPlatformAddressSigner),
    ) -> Result<Identifier, PlatformWalletError> {
        use dash_sdk::platform::transition::put_identity::PutIdentity;
        let (proved, infos, height) = identity
            .put_with_address_funding(&self.sdk, inputs, None, identity_signer, signer, None)
            .await
            .map_err(PlatformWalletError::Sdk)?;
        let id = proved.id();
        // The library's follow-ups (C-funding F8): neither decides anything,
        // and the next sync heals a failure of either.
        (self.wallet.platform())
            .reconcile_address_infos(&infos, height, "registration")
            .await;
        let wallet_id = self.wallet.wallet_id();
        match crate::wallet_read::info_mut_of(&self.wallet).await {
            Ok(mut state) => match (state.identity_manager).add_identity(
                proved,
                index,
                wallet_id,
                self.wallet.persister(),
            ) {
                Ok(()) | Err(PlatformWalletError::IdentityAlreadyExists(_)) => {}
                Err(e) => tracing::warn!(%id, "recording a registration's identity: {e}"),
            },
            Err(e) => tracing::warn!(%id, "recording a registration's identity: {e}"),
        }
        Ok(id)
    }

    async fn identity_exists(&self, id: Identifier) -> Result<(bool, u64), PlatformError> {
        use dash_sdk::platform::Fetch;
        let (identity, at) = Identity::fetch_with_metadata(&self.sdk, id, None).await?;
        Ok((identity.is_some(), at.height))
    }

    async fn prove_shield(
        &self,
        to: [u8; 43],
        credits: u64,
        inputs: BTreeMap<PlatformAddress, (u32, u64)>,
        version: &'static PlatformVersion,
    ) -> Result<StateTransition, dash_sdk::dash_platform_queries::Error> {
        address_transitions::prove_shield(to, credits, inputs, version).await
    }

    async fn shield(
        &self,
        proved: StateTransition,
        (signer, version): (&VaultPlatformAddressSigner, &'static PlatformVersion),
    ) -> Result<(), PlatformWalletError> {
        let sent = address_transitions::shield(&self.sdk, proved, signer, version);
        sent.await.map_err(promote_address_nonce_error_or_sdk)
    }
}

/// The id of the withdrawal document a "Move to Dash wallet" creates when it
/// executes (C-routes C3-9): Drive derives it from the first input's signed
/// nonce, its address and the payout script (rs-drive
/// `address_credit_withdrawal/v0/transformer.rs:66-82` at the pin).
pub(crate) fn exit_document(record: &MoveRecord, network: Network) -> Option<Identifier> {
    use dpp::document::Document;
    use dpp::system_data_contracts::withdrawals_contract;
    use dpp::system_data_contracts::withdrawals_contract::v1::document_types::withdrawal as doc;
    let (first, nonce) = (record.inputs.iter())
        .filter_map(|i| Some((parse(&i.address)?, i.nonce)))
        .min_by_key(|(a, _)| *a)?;
    let script = withdrawal::destination(network, &record.to).ok()?;
    let mut entropy = nonce.to_be_bytes().to_vec();
    entropy.extend_from_slice(&first.to_bytes());
    entropy.extend_from_slice(script.as_bytes());
    Some(Document::generate_document_id_v0(
        &withdrawals_contract::ID,
        &withdrawals_contract::OWNER_ID,
        doc::NAME,
        &entropy,
    ))
}

/// The evidence [`settle_with`] needs for each "Move to Dash wallet" that
/// shares its inputs and nonces with a held move that leaves no document (a
/// top-up, a send, a cancel) and whose nonces `seen`
/// shows taken: its withdrawal document, read by id at or above `seen`'s
/// height, under rule 5 when it applies. A read that fails, is behind or
/// is unverified decides nothing.
async fn exits(
    session: &NetworkSession,
    net: &impl MoveNet,
    moves: &[MoveRecord],
    seen: &Seen,
) -> Exits {
    let network = session.vault.network();
    let mut out = Exits::new();
    let beside_top_up = |m: &MoveRecord| {
        (moves.iter()).any(|t| t.kind.leaves_no_document() && t.holds() && t.key() == m.key())
    };
    for exit in (moves.iter())
        .filter(|m| m.kind == MoveKind::ToCore && m.holds() && m.reached(seen) && beside_top_up(m))
    {
        let Some(id) = exit_document(exit, network) else {
            continue;
        };
        let (read, tally) = trust::scoped(net.withdrawal_document(id)).await;
        let gated = gated(session, session.trust.rule_5());
        match read {
            Ok(_) if gated && !tally.verified() => {
                tracing::info!(id = %exit.id, "an exit's document read was unverified");
            }
            Ok((present, height)) if height >= seen.height => {
                out.insert(exit.id.clone(), present);
            }
            Ok(_) => tracing::info!(id = %exit.id, "an exit's document read was behind"),
            Err(e) => tracing::info!(id = %exit.id, "reading an exit's document: {e}"),
        }
    }
    out
}

/// The most addresses Drive answers for in one request (`max_returned_elements`
/// of the platform version, rs-drive-abci `query/address_funds`).
pub(crate) const MAX_READ_ADDRESSES: usize = 100;

/// How often [`read_at_one_height`] asks again for the requests a new block
/// left behind, and the pause before each.
const HEIGHT_RETRIES: u32 = 8;
const HEIGHT_PAUSE: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_millis(500)
};

/// The requests a read of `addresses` is made of: at most
/// [`MAX_READ_ADDRESSES`] in each, and each of those in `published` in one of
/// its own. Such an address is on Platform beside a username (C-funding F13),
/// so a request naming it with others of the wallet's would tell the node
/// that answers whose they are.
fn read_batches(
    addresses: BTreeSet<PlatformAddress>,
    published: &BTreeSet<PlatformAddress>,
) -> Vec<BTreeSet<PlatformAddress>> {
    let (alone, together): (Vec<_>, Vec<_>) =
        (addresses.into_iter()).partition(|address| published.contains(address));
    (together.chunks(MAX_READ_ADDRESSES))
        .chain(alone.chunks(1))
        .map(|batch| batch.iter().copied().collect())
        .collect()
}

/// The registration fallbacks of `wallet` a create published: marked so by
/// this install ([`dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX`]), or of a row
/// whose create may have ([`registration_shielded::may_be_published`]), as a
/// restored one's without the mark.
///
/// [`registration_shielded::may_be_published`]: super::registration_shielded::may_be_published
async fn published_fallbacks(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<BTreeSet<PlatformAddress>, PlatformError> {
    let prefix = dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX;
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let id = wallet.to_string();
    // The rows first: a fallback is marked before its row is deleted or takes
    // another, so one of the two reads has it whatever runs in between.
    let (rows, given, marked) = session
        .appdb_op(move |db| {
            let rows = db.registration_rows(&id)?;
            #[cfg(test)]
            tests::between_reads(db);
            Ok((
                rows,
                db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX)?,
                db.settings_with_prefix(&scope, prefix)?,
            ))
        })
        .await
        .map_err(PlatformError::from)?;
    let given: HashSet<&str> = (given.iter())
        .filter_map(|(key, _)| key.strip_prefix(dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX))
        .collect();
    let named = (rows.iter()).filter_map(|row| {
        super::registration_shielded::may_be_published(&row.funding, |a| given.contains(a))
            .and_then(|fallback| parse(&fallback))
    });
    Ok((marked.iter())
        .filter_map(|(key, _)| key.strip_prefix(prefix).and_then(parse))
        .chain(named)
        .collect())
}

/// The addresses of `batches` proved at one block height, whatever their
/// number: the requests go out together, and those proved below the newest
/// height are asked again until every one is at it. `platform.unavailable`
/// when blocks keep coming in between: no partial or mixed state is ever
/// returned.
async fn read_at_one_height(
    net: &impl MoveNet,
    batches: &[BTreeSet<PlatformAddress>],
) -> Result<Proved, PlatformError> {
    match batches {
        [] => return net.read(BTreeSet::new()).await,
        [one] => return net.read(one.clone()).await,
        _ => {}
    }
    let mut reads = try_join_all(batches.iter().map(|b| net.read(b.clone()))).await?;
    for retry in 0.. {
        let height = reads.iter().map(|(h, _)| *h).max().unwrap_or_default();
        let behind: Vec<usize> = (0..reads.len()).filter(|&i| reads[i].0 < height).collect();
        if behind.is_empty() {
            return Ok((height, reads.into_iter().flat_map(|(_, r)| r).collect()));
        }
        if retry == HEIGHT_RETRIES {
            break;
        }
        tokio::time::sleep(HEIGHT_PAUSE).await;
        let again = try_join_all(behind.iter().map(|&i| net.read(batches[i].clone()))).await?;
        for (i, read) in behind.into_iter().zip(again) {
            reads[i] = read;
        }
    }
    tracing::warn!(
        addresses = batches.iter().map(BTreeSet::len).sum::<usize>(),
        "the Platform addresses could not be read at one height"
    );
    Err(PlatformError::Unavailable)
}

/// `addresses` read once (module doc, Reads), converted for `network`. With
/// `deadline`, rule 5 applies: under an enforcing mode with the fallback
/// latch set, the read repeats until its proofs used only SPV-verified
/// quorum keys, until then. Without, an unverified read is refused at once.
async fn read(
    session: &NetworkSession,
    net: &impl MoveNet,
    wallet: WalletId,
    addresses: BTreeSet<PlatformAddress>,
    deadline: Option<tokio::time::Instant>,
) -> Result<Seen, PlatformError> {
    let network = session.vault.network();
    let provenance = session.live()?.provenance;
    let waits = session.platform.money_gate.waits();
    let batches = read_batches(addresses, &published_fallbacks(session, wallet).await?);
    let ((height, infos), strict) = loop {
        let (read, tally) = trust::scoped(read_at_one_height(net, &batches)).await;
        let read = read?;
        // Sampled after the read: the read itself may set the latch.
        let used = provenance.fallback_used();
        let gated = session.trust.rule_5() == Rule5::Enforce && used;
        if !gated || tally.verified() {
            let payouts_gated = session.trust.strict_rule_5() == Rule5::Enforce && used;
            break (read, !payouts_gated || tally.verified());
        }
        if deadline.is_none_or(|end| tokio::time::Instant::now() + waits.retry >= end) {
            return Err(Refusal::Unverified.platform());
        }
        tokio::time::sleep(waits.retry).await;
    };
    Ok(Seen {
        height,
        at: (infos.into_iter())
            .map(|(a, i)| (bech32m(&a, network), i))
            .collect(),
        strict,
    })
}

/// [`read`] of `addresses` for a plan, under rule 5: once more when
/// it is [`behind`]. One node a block or two late is common and the SDK asks
/// another each time (#643); a second read behind is the caller's to refuse.
/// Both share rule 5's one wait.
async fn read_to_plan(
    session: &NetworkSession,
    net: &impl MoveNet,
    wallet: WalletId,
    addresses: BTreeSet<PlatformAddress>,
    moves: &[MoveRecord],
) -> Result<Seen, PlatformError> {
    let deadline = Some(tokio::time::Instant::now() + session.platform.money_gate.waits().wait);
    let seen = read(session, net, wallet, addresses.clone(), deadline).await?;
    if behind(moves, &seen).is_ok() {
        return Ok(seen);
    }
    read(session, net, wallet, addresses, deadline).await
}

/// One wallet's moves and activity reads, one at a time.
pub(crate) fn wallet_lock(wallet: WalletId) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<WalletId, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(locks.entry(wallet).or_default())
}

/// The wallet's records in app.sqlite (its local scope).
struct Store {
    appdb: Arc<dw_appdb::AppDb>,
    scope: String,
    applied: FundsApplied,
}

impl Store {
    fn of(session: &NetworkSession, wallet: WalletId) -> Result<Self, PlatformError> {
        Ok(Self {
            appdb: session.live()?.appdb,
            scope: dw_appdb::local_scope(&wallet.to_string()),
            applied: Arc::clone(&session.platform.funds_applied),
        })
    }

    /// Keeps that `fund`, if done, was recorded so in this session, and whether its
    /// apply was `proved`, until a read compares its address.
    fn applied_here(&self, fund: &FundRecord, proved: bool) {
        if fund.state == PlatformActivityState::Done {
            let mut here = self.applied.lock().unwrap_or_else(PoisonError::into_inner);
            here.entry(fund.txid.clone()).or_default().proved |= proved;
        }
    }

    /// Whether the proof read at `height` may be behind one of the `applied`
    /// funds. That a later block tells it for an apply this session proved
    /// rests on the session's SDK alone, which refuses a read behind a proof it
    /// has verified; for any other fund only the time does.
    fn may_be_behind(&self, applied: &[&FundRecord], height: u64) -> bool {
        let mut here = self.applied.lock().unwrap_or_else(PoisonError::into_inner);
        let (now, mut behind) = (unix_now(), false);
        for fund in applied {
            let fund = here.entry(fund.txid.clone()).or_default();
            let (first, at) = *fund.first.get_or_insert((height, now));
            let shown = fund.proved && height > first;
            behind |= !shown && now.saturating_sub(at) < PROOF_WAIT_SECS;
        }
        behind
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dw_appdb::AppDb, &str) -> Result<T, dw_appdb::AppDbError> + Send + 'static,
    ) -> Result<T, PlatformError> {
        let (appdb, scope) = (Arc::clone(&self.appdb), self.scope.clone());
        tokio::task::spawn_blocking(move || f(&appdb, &scope))
            .await
            .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
            .map_err(|e| PlatformError::Storage {
                detail: e.to_string(),
            })
    }

    /// The values under `prefix`; one that does not parse is skipped.
    async fn all<T: DeserializeOwned + Send + 'static>(
        &self,
        prefix: &'static str,
    ) -> Result<Vec<(String, T)>, PlatformError> {
        let rows = self
            .blocking(move |db, scope| db.settings_with_prefix(scope, prefix))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, value)| match serde_json::from_str(&value) {
                Ok(v) => Some((key, v)),
                Err(e) => {
                    tracing::warn!(%key, "an unreadable Platform-address record: {e}");
                    None
                }
            })
            .collect())
    }

    /// Whether the move `id` has a record, also one that can't be read.
    async fn has_move(&self, id: &str) -> Result<bool, PlatformError> {
        let key = format!("{MOVE_PREFIX}{id}");
        self.blocking(move |db, scope| db.setting(scope, &key).map(|v| v.is_some()))
            .await
    }

    async fn delete(&self, key: String) -> Result<(), PlatformError> {
        self.blocking(move |db, scope| db.set_setting_durable(scope, &key, None))
            .await
    }

    /// Writes every `(key, value)` (`None` deletes) in one durable
    /// transaction, and reads them back.
    async fn commit(&self, writes: Vec<(String, Option<String>)>) -> Result<(), PlatformError> {
        if writes.is_empty() {
            return Ok(());
        }
        let read = self
            .blocking(move |db, scope| {
                let batch: Vec<(&str, Option<&str>)> = (writes.iter())
                    .map(|(k, v)| (k.as_str(), v.as_deref()))
                    .collect();
                db.set_settings_durable(scope, &batch)?;
                for (key, value) in &writes {
                    if db.setting(scope, key)? != *value {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .await?;
        if read {
            Ok(())
        } else {
            Err(PlatformError::Storage {
                detail: "a Platform-address record did not read back".into(),
            })
        }
    }

    /// The baseline; a legacy snapshot reads as one at height 0.
    async fn baseline(&self) -> Result<Option<Baseline>, PlatformError> {
        if let Some((_, b)) = self.all::<Baseline>(BASELINE_KEY).await?.into_iter().next() {
            return Ok(Some(b));
        }
        Ok(
            (self.all::<Snapshot>(LEGACY_SNAPSHOT_KEY).await?.into_iter())
                .next()
                .map(|(_, balances)| Baseline {
                    height: 0,
                    balances,
                    falls_read: false,
                }),
        )
    }

    /// Whether this wallet's phrase was made on this device
    /// (`Origin::CreatedHere`, `Origin::Generated`). Only the first read of the
    /// Platform addresses asks this: the search for an identity goes by
    /// `CREATED_HERE_KEY` alone.
    async fn phrase_made_here(&self) -> Result<bool, PlatformError> {
        self.blocking(|db, scope| {
            Ok(db
                .setting(scope, super::bringup::CREATED_HERE_KEY)?
                .is_some()
                || (db.setting(scope, super::bringup::GENERATED_HERE_KEY)?).is_some())
        })
        .await
    }

    /// Whether the next read is a restored wallet's first: what the
    /// addresses hold then is its baseline, and no incoming payment.
    async fn seeds_silently(&self, baseline: Option<&Baseline>) -> Result<bool, PlatformError> {
        Ok(baseline.is_none() && !self.phrase_made_here().await?)
    }

    async fn funds(&self) -> Result<Vec<FundRecord>, PlatformError> {
        Ok((self.all(FUND_PREFIX).await?.into_iter())
            .map(|(_, f)| f)
            .collect())
    }

    /// The `FromShielded` records, oldest first. One whose activity is not
    /// the 32-byte id its key names can never be settled: it is left out,
    /// so it absorbs nothing.
    async fn shielded_records(&self) -> Result<Vec<FromShieldedRecord>, PlatformError> {
        let mut records: Vec<FromShieldedRecord> = (self.all(FROM_SHIELDED_PREFIX).await?)
            .into_iter()
            .filter_map(|(key, r): (String, FromShieldedRecord)| {
                let named = key.strip_prefix(FROM_SHIELDED_PREFIX) == Some(r.activity.as_str());
                if named && hex32(&r.activity).is_some() {
                    return Some(r);
                }
                tracing::warn!(%key, "a FromShielded record with a malformed activity id");
                None
            })
            .collect();
        records.sort_by(|a, b| (a.at, &a.activity).cmp(&(b.at, &b.activity)));
        Ok(records)
    }

    async fn shielded_record(
        &self,
        activity: &str,
    ) -> Result<Option<FromShieldedRecord>, PlatformError> {
        let key = format!("{FROM_SHIELDED_PREFIX}{activity}");
        let value = self
            .blocking(move |db, scope| db.setting(scope, &key))
            .await?;
        (value.map(|v| serde_json::from_str(&v)).transpose()).map_err(|e| PlatformError::Storage {
            detail: format!("an unreadable FromShielded record: {e}"),
        })
    }

    async fn fund(&self, txid: &str) -> Result<Option<FundRecord>, PlatformError> {
        let key = format!("{FUND_PREFIX}{txid}");
        let value = self
            .blocking(move |db, scope| db.setting(scope, &key))
            .await?;
        let record: Option<FundRecord> = value
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| PlatformError::Storage {
                detail: format!("an unreadable Platform-address fund record: {e}"),
            })?;
        if record.as_ref().is_some_and(|r| r.txid != txid) {
            return Err(PlatformError::Storage {
                detail: "a Platform-address fund record names a different transaction".into(),
            });
        }
        Ok(record)
    }

    /// The recorded moves, oldest first. A `pending` one may have been
    /// signed and may execute, whatever the process got to record before
    /// it stopped (module doc, Moves): it holds its inputs' nonces.
    async fn moves(&self) -> Result<Vec<MoveRecord>, PlatformError> {
        let mut moves: Vec<MoveRecord> = (self.all(MOVE_PREFIX).await?.into_iter())
            .map(|(_, m)| m)
            .collect();
        for m in &mut moves {
            if m.state == PlatformActivityState::Pending {
                m.can_land = true;
            }
            m.restore_link();
        }
        moves.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        Ok(moves)
    }
}

/// Whether the stored move `record` ended with nothing signed for it.
pub(super) fn ended_unsigned(record: &str) -> bool {
    serde_json::from_str::<MoveRecord>(record)
        .is_ok_and(|m| m.state == PlatformActivityState::Failed && !m.signed && m.seen_at.is_none())
}

fn json(value: &impl Serialize) -> Result<String, PlatformError> {
    serde_json::to_string(value).map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })
}

fn move_write(record: &MoveRecord) -> Result<(String, Option<String>), PlatformError> {
    let stored = (record.way_out()).then(|| MoveRecord {
        kind: MoveKind::ToContact,
        ..record.clone()
    });
    let value = json(stored.as_ref().unwrap_or(record))?;
    Ok((format!("{MOVE_PREFIX}{}", record.id), Some(value)))
}

/// A write of the app.sqlite settings: the key and its value (`None`
/// deletes it).
type Write = (String, Option<String>);

fn fund_write(record: &FundRecord) -> Result<Write, PlatformError> {
    Ok((format!("{FUND_PREFIX}{}", record.txid), Some(json(record)?)))
}

fn from_shielded_write(record: &FromShieldedRecord) -> Result<Write, PlatformError> {
    Ok((
        format!("{FROM_SHIELDED_PREFIX}{}", record.activity),
        Some(json(record)?),
    ))
}

fn fund_delete(txid: &str) -> Write {
    (format!("{FUND_PREFIX}{txid}"), None)
}

pub(super) fn bech32m(address: &PlatformAddress, network: Network) -> String {
    address.to_bech32m_string(network)
}

pub(super) fn parse(address: &str) -> Option<PlatformAddress> {
    PlatformAddress::from_bech32m_string(address).ok()
}

/// The wallet's funded Platform addresses (bech32m → credits) as the last
/// sync pass left them.
async fn cached(wallet: &PlatformWallet) -> BTreeMap<PlatformAddress, u64> {
    (wallet
        .platform()
        .addresses_with_balances()
        .await
        .into_iter())
    .filter(|(_, c)| *c > 0)
    .collect()
}

/// The payment account's addresses and their DIP-17 paths: those its pool has
/// derived, and those the library loaded a balance of from disk that lie past
/// it, derived first. The library's own selection takes both
/// (`candidate_address_set`), so a reopened wallet can spend from an address no
/// sync has derived again yet (#588). One with credits is marked used, derived or
/// not before, so Receive passes over it; a stored zero says nothing of that, as
/// the library keeps one for every address it looked at. Balances and nonces are
/// never read from here: every plan takes them from its proof.
pub(crate) async fn pool(
    wallet: &PlatformWallet,
) -> Result<BTreeMap<PlatformAddress, DerivationPath>, PlatformError> {
    let account = loaded_account(wallet).await?;
    if account.missing.is_empty() && account.unmarked.is_empty() {
        return Ok(account.derived);
    }
    let found = search(wallet, account.missing.keys().copied().collect()).await?;
    let used: BTreeSet<u32> = (found.iter())
        .filter(|(address, _)| account.missing[address] > 0)
        .map(|(_, index)| *index)
        .chain(account.unmarked)
        .collect();
    if found.is_empty() && used.is_empty() {
        return Ok(account.derived);
    }
    // The pool may have grown since: it is taken as it is now, and an index names
    // the same address in it.
    with_payment_pool(wallet, |pool, source| {
        if let Some(deepest) = found.values().max() {
            let next = pool.highest_generated().map_or(0, |h| h + 1);
            (pool.generate_addresses((deepest + 1).saturating_sub(next), source)).map_err(|e| {
                PlatformError::Internal {
                    detail: e.to_string(),
                }
            })?;
        }
        (used.into_iter()).try_for_each(|index| mark_index_used(pool, index))
    })
    .await?;
    Ok(loaded_account(wallet).await?.derived)
}

/// What [`pool`] finds in the payment account.
struct LoadedAccount {
    derived: BTreeMap<PlatformAddress, DerivationPath>,
    /// The stored balance of each address not derived.
    missing: BTreeMap<PlatformAddress, u64>,
    /// The derived ones with credits and still free to hand out.
    unmarked: BTreeSet<u32>,
}

async fn loaded_account(wallet: &PlatformWallet) -> Result<LoadedAccount, PlatformError> {
    let wm = wallet.wallet_manager().read().await;
    let info = wm
        .get_wallet_info(&wallet.wallet_id())
        .ok_or(PlatformError::WalletNotFound)?;
    let account = info
        .core_wallet
        .platform_payment_managed_account_at_index(ACCOUNT)
        .ok_or_else(|| PlatformError::Internal {
            detail: "the wallet has no Platform payment account".into(),
        })?;
    let mut missing: BTreeMap<PlatformAddress, u64> = (account.address_balances.iter())
        .map(|(a, credits)| (PlatformAddress::P2pkh(a.to_bytes()), *credits))
        .collect();
    let (mut derived, mut unmarked) = (BTreeMap::new(), BTreeSet::new());
    for (index, info) in account.addresses.addresses() {
        let Ok(p2pkh) = PlatformP2PKHAddress::from_address(&info.address) else {
            continue;
        };
        let address = PlatformAddress::P2pkh(p2pkh.to_bytes());
        if missing.remove(&address).is_some_and(|credits| credits > 0) && info.is_available() {
            unmarked.insert(*index);
        }
        derived.insert(address, info.path.clone());
    }
    Ok(LoadedAccount {
        derived,
        missing,
        unmarked,
    })
}

/// How far each address [`search`] did not find was looked for. An account's
/// addresses never change, so nothing is derived for it again until the pool has
/// grown past that.
static NOT_FOUND: std::sync::Mutex<BTreeMap<WalletAddress, u32>> =
    std::sync::Mutex::new(BTreeMap::new());

/// An address looked for in a wallet of a network.
type WalletAddress = (Network, [u8; 32], PlatformAddress);

/// Moves the addresses `pool` holds from index `from` on out of `missing` into
/// `found`, with their indices.
fn take_found(
    pool: &key_wallet::managed_account::address_pool::AddressPool,
    from: u32,
    missing: &mut BTreeSet<PlatformAddress>,
    found: &mut BTreeMap<PlatformAddress, u32>,
) {
    for (index, info) in pool.addresses().range(from..) {
        if let Ok(address) = PlatformAddress::try_from(info.address.clone())
            && missing.remove(&address)
        {
            found.insert(address, *index);
        }
    }
}

/// The indices of `missing` past what the payment account has derived, on a copy
/// of its pool and off the wallet's lock: round after round of
/// [`SEARCH_WINDOW`](crate::restore::SEARCH_WINDOW) while each finds one. The
/// rest are said in the log, and the account goes on without them.
async fn search(
    wallet: &PlatformWallet,
    mut missing: BTreeSet<PlatformAddress>,
) -> Result<BTreeMap<PlatformAddress, u32>, PlatformError> {
    use crate::restore::SEARCH_WINDOW;
    let id = wallet.wallet_id();
    let (mut ahead, source) =
        with_payment_pool(wallet, |pool, source| Ok((pool.clone(), source.clone()))).await?;
    let (network, next) = (
        ahead.network(),
        ahead.highest_generated().map_or(0, |h| h + 1),
    );
    // The pool may have derived some since they were missing from it.
    let mut found = BTreeMap::new();
    take_found(&ahead, 0, &mut missing, &mut found);
    let searched = {
        let known = NOT_FOUND.lock().unwrap_or_else(|e| e.into_inner());
        let far =
            |a| (known.get(&(network, id, a))).is_some_and(|end| *end >= next + SEARCH_WINDOW);
        missing.iter().all(|a| far(*a))
    };
    if searched {
        return Ok(found);
    }
    let (found, missing, end) = tokio::task::spawn_blocking(move || {
        let mut end = next;
        loop {
            ahead.generate_addresses(SEARCH_WINDOW, &source)?;
            let before = found.len();
            take_found(&ahead, end, &mut missing, &mut found);
            end += SEARCH_WINDOW;
            if missing.is_empty() || found.len() == before {
                return Ok::<_, key_wallet::Error>((found, missing, end));
            }
        }
    })
    .await
    .map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })?
    .map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })?;
    if !missing.is_empty() {
        tracing::warn!(
            lost = missing.len(),
            end,
            "addresses with a stored balance are not this account's as far as it was searched"
        );
        let mut known = NOT_FOUND.lock().unwrap_or_else(|e| e.into_inner());
        known.extend(missing.into_iter().map(|a| ((network, id, a), end)));
    }
    Ok(found)
}

/// `DashPay::platform_addresses`: the cached balances; `movable_credits`
/// (and `duffs`, what Home adds) only what an `All` move would take.
pub(crate) async fn balance(
    session: &NetworkSession,
    manager: &Manager,
    wallet: &PlatformWallet,
    network: Network,
) -> PlatformAddressBalance {
    let cached = cached(wallet).await;
    let movable = Limits::at(manager.sdk_arc().version()).map_or(0, |l| movable(&cached, &l));
    let mut addresses: Vec<PlatformAddressRow> = (cached.iter())
        .map(|(a, c)| PlatformAddressRow {
            address: bech32m(a, network),
            credits: *c,
        })
        .collect();
    addresses.sort_by(|a, b| b.credits.cmp(&a.credits).then(a.address.cmp(&b.address)));
    let sync = manager.platform_address_sync();
    let off = address_sends_open_for(session, network).is_err();
    PlatformAddressBalance {
        credits: cached.values().sum(),
        movable_credits: movable,
        duffs: movable / CREDITS_PER_DUFF,
        addresses,
        synced_at: sync.last_sync_unix_seconds(),
        syncing: sync.is_syncing(),
        sends_active: !off && sends_active(manager.sdk_arc().version()).is_ok(),
        sends_off: off.then(|| PLATFORM_ADDRESS_SENDS.into()),
    }
}

/// The library's refusal of a pass while one is in flight
/// (`platform_address_sync.rs:436-439` at the pin); any other `AddressSync`
/// error is the pass's own failure.
const PASS_IN_FLIGHT: &str = "a platform-address sync pass is already in flight";

fn pass_in_flight(e: &PlatformWalletError) -> bool {
    matches!(e, PlatformWalletError::AddressSync(m) if m.starts_with(PASS_IN_FLIGHT))
}

/// `DashPay::sync_platform_addresses`: one pass for the wallet, or the end
/// of the one already running.
pub(crate) async fn sync(
    session: &NetworkSession,
    manager: &Manager,
    wallet_id: WalletId,
) -> Result<(), CreditsError> {
    if !session.platform.enabled() {
        return Err(PlatformError::FeatureOff {
            feature: "platform".into(),
        }
        .into());
    }
    let sync = manager.platform_address_sync_arc();
    let handle = tokio::runtime::Handle::current();
    let pass = Arc::clone(&sync);
    // The library's pass is not `Send`: it runs on the blocking pool.
    let ran = tokio::task::spawn_blocking(move || {
        handle
            .block_on(pass.sync_wallet(&wallet_id.0))
            .map(drop)
            .map_err(Box::new)
    })
    .await
    .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?;
    match ran {
        Ok(()) => {}
        Err(e) if pass_in_flight(&e) && sync.is_syncing() => {
            let until = tokio::time::Instant::now() + PASS_WAIT;
            while sync.is_syncing() {
                if tokio::time::Instant::now() >= until {
                    return Err(PlatformError::Timeout.into());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        Err(e) => return Err(PlatformError::from(*e).into()),
    }
    session
        .hub
        .pump
        .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
    Ok(())
}

/// Settles `moves` against `seen` and records the activity it shows, all
/// in one durable write (module doc), the addresses of `held_funds` not
/// compared. `over`: the network was [`started_over`] since the baseline.
/// Whether anything changed.
async fn observe(
    store: &Store,
    (moves, funds, shielded): (
        &mut [MoveRecord],
        &mut [FundRecord],
        &mut [FromShieldedRecord],
    ),
    held_funds: BTreeSet<String>,
    (seen, exits, docs): (&Seen, &Exits, &Documents),
    over: bool,
) -> Result<bool, PlatformError> {
    let before = moves.to_vec();
    let funds_before = funds.to_vec();
    let shielded_before = shielded.to_vec();
    let mut baseline = store.baseline().await?;
    if over {
        baseline = None;
        for m in moves.iter_mut() {
            // One made on the new chain already has its nonces used there.
            let old = (m.inputs.iter()).any(|i| seen.nonce(&i.address).is_none_or(|n| n < i.nonce));
            let done = m.state == PlatformActivityState::Done;
            if done && old {
                m.seen_at = Some(OLD_CHAIN);
            }
            for input in &mut m.inputs {
                if done {
                    // Also where another device used its nonce here again: what
                    // it took there is no part of these balances.
                    input.unseen = 0;
                } else {
                    // What it held on the old chain says nothing of this one.
                    input.before = 0;
                }
            }
        }
        // Applied here again, what was read of a fund there is still to come, also
        // of one recorded done since the last read.
        let here = (store.applied.lock()).unwrap_or_else(PoisonError::into_inner);
        for fund in funds.iter_mut() {
            if fund.state == PlatformActivityState::Done {
                if !here.contains_key(&fund.txid) {
                    continue;
                }
                fund.unseen = fund.credits;
            }
            fund.absorbed = 0;
            fund.claims.clear();
        }
    }
    settle_with(moves, seen, exits);
    settle_payouts(moves, seen, docs);
    let seed_silently = store.seeds_silently(baseline.as_ref()).await?;
    let mut writes = Vec::new();
    let mut rows = 0;
    let mut seeded = false;
    // A proof older than the baseline's (a node behind) decides nothing.
    let compared = baseline.as_ref().is_none_or(|b| seen.height >= b.height);
    if compared {
        // An earlier build may have read a move this one had settled.
        if baseline.as_ref().is_some_and(|b| !b.falls_read) {
            let settled = moves.iter_mut().zip(&before).filter(|(_, m)| m.unread());
            settled.for_each(|(m, _)| m.rule = HOLD_RULE);
        }
        let (mut pending, mut applied): (Vec<&mut FundRecord>, Vec<_>) = (funds.iter_mut())
            .filter(|f| f.unseen > 0 || f.absorbed > 0)
            .partition(|f| f.state == PlatformActivityState::Pending);
        for fund in &mut applied {
            for other in &mut pending {
                if other.address == fund.address {
                    fund.read_as(other);
                }
            }
        }
        // A pending move's inputs, and those of a group whose nonces are
        // taken while no evidence names its member yet (C3-9, P8, #762):
        // the member settled later carries the fall.
        let deciding = |m: &MoveRecord| m.holds() && m.reached(seen);
        let mut held: BTreeSet<String> = (moves.iter())
            .filter(|m| m.state == PlatformActivityState::Pending || deciding(m))
            .flat_map(|m| m.inputs.iter().map(|i| i.address.clone()))
            .chain(held_funds)
            .chain(
                baseline
                    .iter()
                    .flat_map(|before| before.balances.keys())
                    .filter(|address| !seen.at.contains_key(*address))
                    .cloned(),
            )
            .collect();
        let balances = seen.balances();
        let credits_at = |a: &str| balances.get(a).copied().unwrap_or(0);
        let mut falls = Fall::to_read(moves, seen, baseline.as_ref());
        let recent = |at: u64| unix_now().saturating_sub(at) < FUND_WAIT_SECS;
        // A proof from before a done move is not compared for an address the
        // baseline does not list, or with an applied fund to read there: it shows
        // what the move took as still there, and a rise would spend the fund.
        let older = |m: &&MoveRecord| m.group.is_none() && !m.reached(seen) && recent(m.at);
        for m in moves.iter().filter(older) {
            let inputs = m.inputs.iter().filter(|i| i.unseen > 0);
            let addresses = inputs.map(|i| &i.address);
            let waits = |a: &&String| {
                listed(baseline.as_ref(), a).is_none() || !applied_to(funds, a).is_empty()
            };
            held.extend(addresses.filter(waits).cloned());
        }
        // A proof behind an applied fund would spend its rise on what came
        // before the move: the address waits for one that shows it.
        for (address, fall) in falls.iter().filter(|(_, fall)| recent(fall.at)) {
            let is = credits_at(address);
            let applied = applied_to(funds, address);
            if fall.doubts(is, &applied) && store.may_be_behind(&applied, seen.height) {
                held.insert(address.clone());
            }
        }
        // Nor does a proof show all of an address's applied funds that shows it
        // risen by less, also beside a move's fall the wait above leaves. No rise
        // tells of funds no larger than their estimates may be off by: as the wait
        // starts again with the app, a day after the last one it is over.
        for address in funds.iter().filter(|f| f.unseen > 0).map(|f| &f.address) {
            let fell = match falls.get(address) {
                Some(fall) if recent(fall.at) => continue,
                Some(fall) => fall.least,
                None => (moves.iter().filter(|m| m.reached(seen)))
                    .flat_map(|m| &m.inputs)
                    .filter(|i| i.address == *address)
                    .map(|i| i.unseen)
                    .sum(),
            };
            let was = listed(baseline.as_ref(), address).unwrap_or(0);
            let is = credits_at(address).saturating_add(fell);
            let applied = applied_to(funds, address);
            let risen = is.saturating_sub(was).saturating_add(off(&applied));
            let less = risen < applied.iter().map(|f| f.unseen).sum();
            let small = off(&applied) >= applied.iter().map(|f| f.credits).sum();
            if (less || (small && applied.iter().any(|f| recent(f.at))))
                && store.may_be_behind(&applied, seen.height)
            {
                held.insert(address.clone());
            }
        }
        // A pending fund would take what came before the move for its own.
        let waits = |f: &&FundRecord| {
            f.expects() > 0
                && listed(baseline.as_ref(), &f.address).is_none()
                && falls.get(&f.address).is_some_and(|fall| recent(fall.at))
        };
        if !seed_silently {
            held.extend(funds.iter().filter(waits).map(|f| f.address.clone()));
        }
        // On a restored wallet's first read, defer seeding while any funded
        // address is held, or one a move drew from, so its pre-existing balance
        // is not omitted from the baseline and falsely reported as incoming on
        // the next read.
        let drawn = moves.iter().flat_map(|m| &m.inputs).map(|i| &i.address);
        let defer_seed = seed_silently && balances.keys().chain(drawn).any(|a| held.contains(a));
        if !defer_seed {
            falls.retain(|a, _| !held.contains(a));
            for m in moves.iter_mut() {
                let read: Vec<bool> = (m.inputs.iter())
                    .map(|i| {
                        falls.contains_key(&i.address)
                            && Fall::counts(m, &i.address, seen, baseline.as_ref())
                    })
                    .collect();
                for (input, _) in m.inputs.iter_mut().zip(read).filter(|(_, read)| *read) {
                    input.unseen = 0;
                }
            }
            // A move the proof does not show yet took nothing of its balances.
            let mut unseen: BTreeMap<String, u64> = BTreeMap::new();
            for input in (moves.iter().filter(|m| m.reached(seen))).flat_map(|m| &m.inputs) {
                *unseen.entry(input.address.clone()).or_default() += input.unseen;
            }
            let mut arriving: BTreeMap<String, u64> = BTreeMap::new();
            let mut expected: BTreeMap<String, u64> = BTreeMap::new();
            for fund in funds.iter() {
                *arriving.entry(fund.address.clone()).or_default() += fund.unseen;
                *expected.entry(fund.address.clone()).or_default() += fund.expects();
            }
            for record in shielded.iter() {
                *expected.entry(record.to.clone()).or_default() += record.expects();
            }
            let mut expecting = expected.clone();
            // Funds applied where no move is read: one completed with its estimate
            // may have added more, which did not arrive besides.
            let risen: BTreeSet<String> = (funds.iter())
                .filter(|f| f.unseen > 0 && seen.at.contains_key(&f.address))
                .map(|f| f.address.clone())
                .filter(|a| !held.contains(a) && !falls.contains_key(a))
                .collect();
            for address in &risen {
                *arriving.entry(address.clone()).or_default() += off(&applied_to(funds, address));
            }
            // A restored wallet's balances from before its first read are no
            // rows, moved or not.
            let mut came = balances.clone();
            for (address, fall) in falls.iter().filter(|_| !seed_silently) {
                let is = came.entry(address.clone()).or_default();
                let arrived = arriving.get(address).copied().unwrap_or(0);
                let applied = applied_to(funds, address);
                let off = off(&applied);
                let apart = applied.iter().all(|f| f.unseen > off.saturating_mul(2));
                let had = listed(baseline.as_ref(), address).unwrap_or(0);
                *is = fall.undone(*is, had, (arrived, off, apart));
            }
            let (mut found, mut next) = changes(
                baseline.as_ref().map(|b| &b.balances),
                &came,
                &held,
                &mut unseen,
                &mut arriving,
                &mut expecting,
                (unix_now(), seen.height),
            );
            for (address, fall) in &falls {
                // A fund the proof shows is read, whether a rise is left or not.
                let (is, applied) = (credits_at(address), applied_to(funds, address));
                if !(fall.doubts(is, &applied) && store.may_be_behind(&applied, seen.height)) {
                    arriving.insert(address.clone(), 0);
                }
                match balances.get(address) {
                    Some(&is) => next.insert(address.clone(), is),
                    None => next.remove(address),
                };
            }
            // A fund whose rise another spend took is read, too.
            for address in &risen {
                if !store.may_be_behind(&applied_to(funds, address), seen.height) {
                    arriving.insert(address.clone(), 0);
                }
            }
            // So is a fall an earlier build left unread: the address no longer
            // listed, it would be added back.
            for m in moves.iter_mut().filter(|m| m.reached(seen)) {
                for input in &mut m.inputs {
                    if falls.contains_key(&input.address) {
                        input.unseen = 0;
                    }
                }
            }
            // What the pending funds took of a rise, the oldest's first.
            let mut took: BTreeMap<String, u64> = (expected.into_iter())
                .map(|(a, e)| {
                    let left = expecting.get(&a).copied().unwrap_or(0);
                    (a, e - left)
                })
                .collect();
            let now = now_nanos();
            let mut pending: Vec<&mut FundRecord> =
                funds.iter_mut().filter(|f| f.expects() > 0).collect();
            pending.sort_by(|a, b| (a.at, &a.txid).cmp(&(b.at, &b.txid)));
            for fund in pending {
                if let Some(left) = took.get_mut(&fund.address) {
                    let n = fund.expects().min(*left);
                    fund.absorbed += n;
                    if n > 0 && shielded.iter().any(|r| r.to == fund.address) {
                        fund.claims.push(Claim {
                            at: now,
                            credits: n,
                        });
                    }
                    *left -= n;
                }
            }
            for record in shielded.iter_mut().filter(|r| r.expects() > 0) {
                if let Some(left) = took.get_mut(&record.to) {
                    let n = record.expects().min(*left);
                    record.absorb(n, now);
                    *left -= n;
                }
            }
            // A done move's fall and an applied fund's rise, once read, are
            // spent.
            for input in (moves.iter_mut().filter(|m| m.reached(seen))).flat_map(|m| &mut m.inputs)
            {
                if unseen.get(&input.address) == Some(&0) {
                    input.unseen = 0;
                }
            }
            for fund in funds.iter_mut() {
                if arriving.get(&fund.address) == Some(&0) {
                    fund.unseen = 0;
                }
            }
            // A done record's rise still to read is what this read found
            // incoming on its address, as far as it reaches, the oldest
            // record's first (they are stored in that order). The first read
            // above the height it was settled done at that compares its
            // address shows its credit: what that read did not find is no
            // later rise's.
            for record in shielded.iter_mut().filter(|r| r.unseen > 0) {
                let row = (found.iter_mut()).find(|row| {
                    row.kind == PlatformActivityKind::Incoming
                        && row.address.as_deref() == Some(record.to.as_str())
                });
                if let Some(row) = row {
                    let n = record.unseen.min(row.credits);
                    record.unseen -= n;
                    row.credits -= n;
                }
                if seen.height > record.done_height
                    && seen.at.contains_key(&record.to)
                    && !held.contains(&record.to)
                {
                    record.unclaimed += std::mem::take(&mut record.unseen);
                }
            }
            if seed_silently {
                found.retain(|row| row.kind != PlatformActivityKind::Incoming);
            }
            found.retain(|row| row.credits > 0);
            for row in &found {
                let address = row.address.as_deref().unwrap_or("");
                let key = format!("{ROW_PREFIX}{:020}/{:020}/{address}", row.at, seen.height);
                writes.push((key, Some(json(row)?)));
            }
            rows = found.len();
            let next = Baseline {
                height: seen.height,
                balances: next,
                falls_read: true,
            };
            if baseline.as_ref() != Some(&next) {
                writes.push((BASELINE_KEY.to_owned(), Some(json(&next)?)));
                writes.push((LEGACY_SNAPSHOT_KEY.to_owned(), None));
                seeded = baseline.is_none() && !next.balances.is_empty();
            }
        }
    }
    if over && !writes.iter().any(|(key, _)| key == BASELINE_KEY) {
        writes.push((BASELINE_KEY.to_owned(), None));
    }
    let mut changed = rows > 0 || seeded;
    for (m, was) in moves.iter().zip(&before) {
        if m != was {
            writes.push(move_write(m)?);
            changed = true;
        }
    }
    for (f, was) in funds.iter().zip(&funds_before) {
        if f != was {
            writes.push(fund_write(f)?);
        }
    }
    for (r, was) in shielded.iter().zip(&shielded_before) {
        if r != was {
            writes.push(from_shielded_write(r)?);
        }
    }
    store.commit(writes).await?;
    if compared {
        let mut here = (store.applied.lock()).unwrap_or_else(PoisonError::into_inner);
        for fund in funds.iter().filter(|f| f.unseen == 0) {
            here.remove(&fund.txid);
        }
    }
    Ok(changed)
}

/// Every address a read for the wallet covers: the payment account's and
/// any a recorded move signed.
fn covered(
    pool: &BTreeMap<PlatformAddress, DerivationPath>,
    moves: &[MoveRecord],
) -> BTreeSet<PlatformAddress> {
    (pool.keys().copied())
        .chain(
            moves
                .iter()
                .flat_map(|m| m.inputs.iter().filter_map(|i| parse(&i.address))),
        )
        .collect()
}

/// One proved read of the payment account's addresses under rule 5, for a
/// plan that signs no other record's terms: `credits.move_pending` while a
/// move of the wallet holds nonces the read shows unused.
pub(crate) struct ProvedRead {
    pub(crate) balances: BTreeMap<PlatformAddress, u64>,
    /// Platform's stored nonce of each address it holds.
    pub(crate) nonces: BTreeMap<PlatformAddress, u32>,
}

pub(crate) async fn proved_read(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
) -> Result<ProvedRead, CreditsError> {
    let lock = wallet_lock(wallet_id);
    let _one = lock.lock().await;
    let network = session.vault.network();
    let pool = pool(wallet).await?;
    let moves = Store::of(session, wallet_id)?.moves().await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    // As the registration will refuse it (#643).
    behind(&moves, &seen)?;
    if let Some(m) = (moves.iter()).find(|m| m.holds() && !m.reached(&seen)) {
        return Err(CreditsError::MovePending { id: m.id.clone() });
    }
    let nonces = (pool.keys())
        .filter_map(|a| Some((*a, seen.nonce(&bech32m(a, network))?)))
        .collect();
    Ok(ProvedRead {
        balances: proved_balances(&pool, &seen, network),
        nonces,
    })
}

/// The proved balances of the payment account's addresses.
fn proved_balances(
    pool: &BTreeMap<PlatformAddress, DerivationPath>,
    seen: &Seen,
    network: Network,
) -> BTreeMap<PlatformAddress, u64> {
    (pool.keys())
        .filter_map(|a| {
            let key = bech32m(a, network);
            if seen.nonce(&key) == Some(u32::MAX) {
                return None;
            }
            Some((*a, seen.credits(&key)?))
        })
        .filter(|(_, c)| *c > 0)
        .collect()
}

/// The activity, for a caller that settles a payment on it: a close waits
/// for its read.
pub(crate) async fn activity(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
) -> Result<Vec<PlatformActivity>, CreditsError> {
    activity_with(net, session, (wallet, wallet_id), false).await
}

/// `DashPay::platform_activity`. While nothing is [`unsettled`] its read of
/// the addresses only refreshes the screen, so a close ends it (#3242):
/// nothing it read is stored, and the call is `network_not_open`, never the
/// rows without it. A restored wallet's first read is waited for too: a
/// payment that comes before the next one would count as held before
/// ([`Store::seeds_silently`]).
pub(crate) async fn shown_activity(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
) -> Result<Vec<PlatformActivity>, CreditsError> {
    activity_with(net, session, (wallet, wallet_id), true).await
}

/// Whether a read of the addresses may settle one of the records. What a
/// settled one still has to see on them is kept with it for the next read.
pub(crate) fn unsettled(
    moves: &[MoveRecord],
    funds: &[FundRecord],
    shielded: &[FromShieldedRecord],
) -> bool {
    moves.iter().any(MoveRecord::holds)
        || (funds.iter()).any(|f| f.state == PlatformActivityState::Pending)
        || (shielded.iter()).any(|r| r.state == PlatformActivityState::Pending && r.armed)
}

async fn activity_with(
    net: &impl MoveNet,
    session: &NetworkSession,
    (wallet, wallet_id): (&PlatformWallet, WalletId),
    ends_at_close: bool,
) -> Result<Vec<PlatformActivity>, CreditsError> {
    // Every recorded fallback is derived into the pool first, so the read
    // below covers a refund to one after a reload. Unreadable, the read
    // goes on without them, as before.
    if let Err(e) = retire_handed_out(session, wallet).await {
        tracing::info!("restoring the Platform address records before reading activity: {e}");
    }
    let lock = wallet_lock(wallet_id);
    let _one = lock.lock().await;
    let store = Store::of(session, wallet_id)?;
    let mut moves = store.moves().await?;
    let mut funds = store.funds().await?;
    let held = fund_holds(session, wallet_id);
    let pending = (funds.iter())
        .filter(|f| f.state == PlatformActivityState::Pending)
        .filter_map(FundRecord::outpoint);
    let ev = super::unfinished_funds::fund_evidence(session, wallet_id, wallet, pending).await;
    let completed = reconcile(&store, &mut funds, &ev, &held).await?;
    let (mut shielded, settled) = from_shielded(session, wallet_id, &store).await?;
    let pool = pool(wallet).await?;
    let reading = async {
        let seen = read(session, net, wallet_id, covered(&pool, &moves), None).await?;
        let over = started_over(session, net, wallet_id, (&store, &moves), (&pool, &seen)).await;
        Ok::<_, PlatformError>((seen, over))
    };
    let ends_at_close = ends_at_close
        && !unsettled(&moves, &funds, &shielded)
        && !store
            .seeds_silently(store.baseline().await?.as_ref())
            .await?;
    let seen = if ends_at_close {
        tokio::select! {
            biased;
            () = session.gate.until_closed() => {
                return Err(PlatformError::from(session.not_open()).into());
            }
            seen = reading => seen,
        }
    } else {
        reading.await
    };
    let observed = match seen {
        Ok((seen, over)) => {
            let over = over?;
            let exits = exits(session, net, &moves, &seen).await;
            let docs = documents(session, net, &moves, &seen).await;
            let records = (&mut moves[..], &mut funds[..], &mut shielded[..]);
            observe(&store, records, held, (&seen, &exits, &docs), over).await?
        }
        Err(e) => {
            // Nothing is known: what is stored stands.
            tracing::info!("reading the Platform addresses for their activity: {e}");
            false
        }
    };
    let changed = completed || settled || observed;
    super::contact_payout::settled(session, wallet_id, &moves).await;
    let mut stored = store.all::<PlatformActivity>(ROW_PREFIX).await?;
    // Keys sort by time: the oldest beyond the kept ones go.
    while stored.len() > ROWS_KEPT {
        let (key, _) = stored.remove(0);
        store.delete(key).await?;
    }
    if changed {
        session
            .hub
            .pump
            .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
    }
    let mut out: Vec<PlatformActivity> = (stored.into_iter().map(|(_, r)| r))
        .chain(moves.iter().map(MoveRecord::activity))
        .chain(funds.iter().map(|f| {
            let mut row = f.activity();
            if row.pending_dispatch == Some(PendingDispatch::Queued)
                && f.outpoint().is_some_and(|at| ev.sent.contains(&at))
            {
                row.pending_dispatch = Some(PendingDispatch::Broadcast);
            }
            row
        }))
        .chain(
            shielded
                .iter()
                .filter(|r| r.listed())
                .map(FromShieldedRecord::activity),
        )
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    super::contact_payout::name_rows(session, wallet, wallet_id, &mut out).await;
    Ok(out)
}

/// Where a move pays.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target<'a> {
    /// One of the wallet's Core receiving addresses (a withdrawal), and what
    /// the Dash is for.
    Core(&'a str, super::MovePurpose),
    /// A Platform address, checked by [`recipient`] (a transfer).
    Platform(PlatformAddress, Option<&'a super::TipBinding>),
    /// A DashPay contact's Core address, reserved by the contact leg
    /// inside the same call, never given by the host (C-funding P4).
    Contact,
    /// One of the wallet's own identities (a top-up, C-routes C3-2).
    Identity(&'a Identity),
    /// One of the wallet's own Platform addresses, never an input: the
    /// cancel of a held withdrawal or contact payout (#762), a transfer at
    /// its inputs and nonces that pays no one.
    Cancel(PlatformAddress),
    /// The wallet's own shielded account's payment address (raw Orchard
    /// bytes): a shield from the addresses (C-routes C1a).
    Shielded([u8; 43]),
}

impl Target<'_> {
    fn kind(&self) -> MoveKind {
        match self {
            Target::Core(..) => MoveKind::ToCore,
            Target::Platform(..) | Target::Cancel(_) => MoveKind::Transfer,
            Target::Contact => MoveKind::ToContact,
            Target::Identity(_) => MoveKind::ToIdentity,
            Target::Shielded(_) => MoveKind::ToShielded,
        }
    }

    pub(crate) fn limits(&self, version: &PlatformVersion) -> Result<Limits, PlatformError> {
        match self {
            Target::Core(..) => Limits::at(version),
            Target::Platform(..) | Target::Cancel(_) => Ok(Limits::transfer_at(version)),
            Target::Contact => Limits::to_contact_at(version),
            Target::Identity(_) => Ok(Limits::top_up_at(version)),
            Target::Shielded(_) => Limits::shield_at(version),
        }
    }

    pub(crate) fn plan(
        &self,
        balances: &BTreeMap<PlatformAddress, u64>,
        amount: WithdrawAmount,
        limits: &Limits,
    ) -> Result<Plan, CreditsError> {
        match self {
            Target::Core(..) | Target::Contact => plan(balances, amount, limits),
            Target::Platform(..) | Target::Cancel(_) => transfer_plan(balances, amount, limits),
            Target::Identity(_) => return top_up_plan(balances, amount, limits),
            Target::Shielded(_) => return shield_plan(balances, amount, limits),
        }
        .map_err(|r| r.error(self.kind(), limits))
    }
}

/// The plan of a move to `target` while `held` may still execute: from its
/// inputs only, so it signs at the same nonces (a send beside a hold is
/// only the exact retry its quote named, [`run`]).
fn plan_beside(
    target: &Target<'_>,
    mut balances: BTreeMap<PlatformAddress, u64>,
    amount: WithdrawAmount,
    limits: &Limits,
    held: Option<&MoveRecord>,
    network: Network,
) -> Result<Plan, CreditsError> {
    if let Some(held) = held {
        let only: BTreeSet<&str> = held.inputs.iter().map(|i| i.address.as_str()).collect();
        balances.retain(|a, _| only.contains(bech32m(a, network).as_str()));
    }
    target.plan(&balances, amount, limits)
}

/// The cancel of `held` (#762): each input gives what it gave `held`, and
/// the one output pays the fee, so it signs at `held`'s inputs whatever the
/// fee source keeps now. Refused when the output, less the fee band, would
/// fall below a transfer's least output.
fn cancel_plan(held: &MoveRecord, limits: &Limits) -> Result<Plan, CreditsError> {
    let inputs: BTreeMap<PlatformAddress, u64> = (held.inputs.iter())
        .map(|i| parse(&i.address).map(|a| (a, i.credits)))
        .collect::<Option<_>>()
        .ok_or(PlatformError::Unavailable)?;
    let (&fee_source, _) = inputs.first_key_value().ok_or(PlatformError::Unavailable)?;
    let given: u64 = inputs.values().sum();
    if given < limits.min.saturating_add(limits.keep(inputs.len())) {
        return Err(CreditsError::SendOutOfRange { min: limits.min });
    }
    Ok(Plan {
        fee: limits.fee(inputs.len()),
        inputs,
        fee_source,
        reserve: 0,
        fee_from_output: true,
    })
}

/// A quoted send (`PlatformSendQuote::operation`): what `platform_send`
/// pays, once. `retry_of`: the held send it re-signs; `None`, a new send,
/// which any hold refuses. `credits`: the quote's planned debit, the cap
/// of the grant issued for it; `grant`: that grant, the one that pays it.
/// `plan`: what the quote showed; a new send signs only a plan that takes
/// its fee the same way.
#[derive(Debug)]
struct SendOp {
    wallet: WalletId,
    to: String,
    amount: WithdrawAmount,
    retry_of: Option<String>,
    credits: u64,
    grant: Option<String>,
    plan: Plan,
}

/// The session's quoted sends not yet sent, the newest [`OPS_KEPT`]. Ids
/// are 128 random bits, so none repeats in this session or another (a
/// restart): an id from before matches nothing. Beside them every grant issued for
/// a quoted send, kept on when that is sent or no longer kept: none pays anything
/// else.
#[derive(Debug, Default)]
pub(crate) struct SendOps(Mutex<Vec<(String, SendOp)>>, Mutex<Vec<String>>);

const OPS_KEPT: usize = 256;

fn unknown_op() -> PlatformError {
    PlatformError::InvalidArgument {
        detail: "no quoted payment has that operation id; quote it again".into(),
    }
}

impl SendOps {
    fn ops(&self) -> std::sync::MutexGuard<'_, Vec<(String, SendOp)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bound(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.1.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn issue(&self, op: SendOp) -> String {
        let id = format!("op-{:032x}", rand::random::<u128>());
        let mut ops = self.ops();
        ops.push((id.clone(), op));
        if ops.len() > OPS_KEPT {
            ops.remove(0);
        }
        id
    }

    fn with<T>(
        &self,
        id: &str,
        wallet: WalletId,
        f: impl FnOnce(&mut Vec<(String, SendOp)>, usize) -> Result<T, PlatformError>,
    ) -> Result<T, PlatformError> {
        let mut ops = self.ops();
        let at = (ops.iter())
            .position(|(i, op)| i == id && op.wallet == wallet)
            .ok_or_else(unknown_op)?;
        f(&mut ops, at)
    }

    /// The cap of the grant for the quoted send `id` of `wallet`: its
    /// planned debit.
    pub(crate) fn cap(&self, id: &str, wallet: WalletId) -> Result<u64, PlatformError> {
        self.with(id, wallet, |ops, at| Ok(ops[at].1.credits))
    }

    /// Makes `grant`, just issued for it, the grant that pays `id`, and
    /// returns the grant it replaces, which no longer pays it.
    pub(crate) fn bind(
        &self,
        id: &str,
        wallet: WalletId,
        grant: &str,
    ) -> Result<Option<String>, PlatformError> {
        self.with(id, wallet, |ops, at| {
            self.bound().push(grant.to_owned());
            Ok(ops[at].1.grant.replace(grant.to_owned()))
        })
    }

    /// Whether `flow` may redeem `grants`: none pays a quoted send it does not
    /// make.
    pub(crate) fn admit(&self, flow: FlowKind, grants: &[String]) -> bool {
        flow == FlowKind::PlatformAddressSend || !self.bound().iter().any(|g| grants.contains(g))
    }

    /// Whether the quoted send `id` of `wallet` is a held send's retry;
    /// `false` for none.
    pub(super) fn retries(&self, id: &str, wallet: WalletId) -> bool {
        self.with(id, wallet, |ops, at| Ok(ops[at].1.retry_of.is_some()))
            .unwrap_or(false)
    }

    /// Takes the quoted send `id` of `wallet` to pay under `grant`: each is
    /// sent at most once, and only under the grant issued for it. Any other
    /// grant (one issued for another send, or for none) is
    /// `platform.grant_invalid` before anything is redeemed, and the send
    /// stays quoted.
    fn take(&self, id: &str, wallet: WalletId, grant: &str) -> Result<SendOp, PlatformError> {
        self.with(id, wallet, |ops, at| {
            if ops[at].1.grant.as_deref() != Some(grant) {
                return Err(PlatformError::GrantInvalid);
            }
            Ok(ops.remove(at).1)
        })
    }

    /// A new process's registry: nothing quoted.
    #[cfg(test)]
    pub(crate) fn reset(&self) {
        self.ops().clear();
    }
}

/// `to` as a Platform address a send of the wallet with `pool` may pay on
/// `network`: a DIP-18 P2PKH or P2SH address whose HRP is the network's
/// (dw-uri's classification, as Pay's; dpp's own parse takes either HRP),
/// and none of the wallet's own.
pub(crate) fn recipient(
    network: Network,
    to: &str,
    pool: &BTreeMap<PlatformAddress, DerivationPath>,
) -> Result<PlatformAddress, RecipientProblem> {
    use dw_uri::keyio::{AddressKind, PlatformDestination, classify_address};
    let address = match classify_address(to, network) {
        AddressKind::Platform(PlatformDestination::PubKeyHash(h)) => PlatformAddress::P2pkh(h),
        AddressKind::Platform(PlatformDestination::ScriptHash(h)) => PlatformAddress::P2sh(h),
        AddressKind::Core(_) => return Err(RecipientProblem::Core),
        AddressKind::Shielded(_) => return Err(RecipientProblem::Shielded),
        AddressKind::Invalid(_) => {
            let other = match network {
                Network::Mainnet => Network::Testnet,
                _ => Network::Mainnet,
            };
            return Err(match classify_address(to, other) {
                AddressKind::Invalid(_) => RecipientProblem::Malformed,
                _ => RecipientProblem::Network,
            });
        }
    };
    if pool.contains_key(&address) {
        return Err(RecipientProblem::Own);
    }
    Ok(address)
}

/// Platform sends need address funds transitions
/// (`ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION`): below it a send is
/// `platform.feature_off{feature: "platform_addresses"}`.
pub(super) fn sends_active(version: &PlatformVersion) -> Result<(), PlatformError> {
    use dpp::version::feature_initial_protocol_versions::ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION;
    if version.protocol_version < ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION {
        return Err(PlatformError::FeatureOff {
            feature: "platform_addresses".into(),
        });
    }
    Ok(())
}

/// Settles `moves` in memory by `seen` and the evidence read for it, as
/// [`observe`] does before it stores them.
async fn settle_by_evidence(
    session: &NetworkSession,
    net: &impl MoveNet,
    moves: &mut [MoveRecord],
    seen: &Seen,
) {
    let evidence = exits(session, net, moves, seen).await;
    let docs = documents(session, net, moves, seen).await;
    settle_with(moves, seen, &evidence);
    settle_payouts(moves, seen, &docs);
}

/// `DashPay::move_to_core_quote`.
pub(crate) async fn quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    amount: WithdrawAmount,
) -> Result<MoveToCoreQuote, CreditsError> {
    let network = session.vault.network();
    let mut moves = Store::of(session, wallet_id)?.moves().await?;
    held_exit_open_for(session, network, &moves)?;
    sends_active(net.sends_version().await)?;
    let pool = pool(wallet).await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    // As the move will decide: settled by this read and its evidence, so a
    // record proved unexecuted offers its exit with no Activity read before.
    settle_by_evidence(session, net, &mut moves, &seen).await;
    if !(moves.iter()).any(|m| m.holds() && !m.reached(&seen)) {
        address_sends_open_for(session, network)?;
    }
    // As the move will refuse it (#643).
    behind(&moves, &seen)?;
    // A move, send, cancel, contact payment, top-up or registration's create
    // not settled: the move beside it takes exactly its inputs (C-routes
    // C3-9, #762, #1006), as `run` plans it, so Confirm shows that move; one
    // Platform has not answered holds the next move, as the move refuses it.
    let held = beside(&moves, &seen);
    if let Some(h) = held.filter(|h| h.state == PlatformActivityState::Pending) {
        return Err(CreditsError::MovePending { id: h.id.clone() });
    }
    // A held cancel is exited only by a move named its exit, or the exit of
    // its identical re-send that Platform answered.
    if let Some(c) = (moves.iter()).find(|m| {
        m.cancel_of.is_some()
            && m.holds()
            && !m.reached(&seen)
            && (m.state == PlatformActivityState::Pending || held.is_none_or(|h| !resends(h, m)))
    }) {
        return Err(CreditsError::MovePending { id: c.id.clone() });
    }
    let version = net.version();
    let target = Target::Core("", super::MovePurpose::Own);
    let limits = target.limits(version)?;
    let balances = proved_balances(&pool, &seen, network);
    let planned = plan_beside(&target, balances, amount, &limits, held, network)?;
    // Its exit signs exactly its inputs, so a plan of only some of them
    // (an amount) is refused here, as the move would refuse it.
    if let Some(h) = held {
        let inputs: BTreeSet<&str> = h.inputs.iter().map(|i| i.address.as_str()).collect();
        let addresses: Vec<String> = (planned.inputs.keys())
            .map(|a| bech32m(a, network))
            .collect();
        if addresses.len() != inputs.len() || !addresses.iter().all(|a| inputs.contains(a.as_str()))
        {
            address_sends_open_for(session, network)?;
            return Err(CreditsError::MovePending { id: h.id.clone() });
        }
    }
    let taken: BTreeSet<String> = match held {
        Some(c) if c.cancel_of.is_some() => paid_at(&moves, c).map(str::to_owned).collect(),
        _ => BTreeSet::new(),
    };
    let to = session
        .current_receiving_address(wallet_id, &taken)
        .await
        .map_err(PlatformError::from)?;
    let credits = planned.may_lose();
    let withdrawal_credits = planned.credits();
    Ok(MoveToCoreQuote {
        credits,
        fee_credits: planned.fee,
        withdrawal_credits,
        expected_duffs: withdrawal::expected_duffs(withdrawal_credits, version)?,
        to: to.to_string(),
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: credits,
        },
        exit_of: (held.filter(|h| named_exit(h, version))).map(|h| h.id.clone()),
    })
}

/// The held record a move to Core is planned beside (C-routes C3-9, #762):
/// one that leaves no document and may still execute (a top-up or a
/// registration's create also once its nonces are taken), else any that
/// may still execute whose nonces are not taken.
fn beside<'m>(moves: &'m [MoveRecord], seen: &Seen) -> Option<&'m MoveRecord> {
    let open = |m: &&MoveRecord| m.holds() && (m.kind.held_as_top_up() || !m.reached(seen));
    (moves.iter())
        .filter(open)
        .find(|m| m.kind.leaves_no_document())
        .or_else(|| (moves.iter()).find(|m| m.holds() && !m.reached(seen)))
}

/// A held withdrawal or payout with no cancel at `version`: its cancel's
/// output, less the fee, would fall below a transfer's least
/// (`cancel_plan`'s `credits.send_out_of_range`, #1006).
fn uncancellable(held: &MoveRecord, version: &PlatformVersion) -> bool {
    held.kind.withdraws()
        && matches!(
            cancel_plan(held, &Limits::transfer_at(version)),
            Err(CreditsError::SendOutOfRange { .. })
        )
}

/// The addresses the held withdrawals and payouts at `cancel`'s inputs pay,
/// but for its own exits and those of its identical re-sends. The exit
/// beside a held cancel pays none of them, as its quote picks its address,
/// so its document is its own (#1006); a second exit may pay the first
/// one's, as exits paying one address share one document.
fn paid_at<'m>(moves: &'m [MoveRecord], cancel: &'m MoveRecord) -> impl Iterator<Item = &'m str> {
    let key = cancel.key();
    let own = move |id: &str| (moves.iter()).any(|c| c.id == id && resends(cancel, c));
    (moves.iter())
        .filter(move |m| m.holds() && m.kind.withdraws() && m.key() == key)
        .filter(move |m| !m.exit_of.as_deref().is_some_and(own))
        .map(|m| m.to.trim())
}

/// `m` is the transfer `named` signed again: itself, its identical retry,
/// or, of a cancel, its identical re-send of the same record (#762, #1006).
/// The exit of `named` follows these, and no other member that leaves no
/// document.
fn resends(named: &MoveRecord, m: &MoveRecord) -> bool {
    named.kind == MoveKind::Transfer && m.cancel_of == named.cancel_of && m.terms() == named.terms()
}

/// The move beside `held` is its named exit: beside a record that leaves
/// no document (a top-up, a send, a cancel), which only the exit's document
/// tells apart from it, and beside a withdrawal or payout that has no
/// cancel (#762, #1006). Beside one that has a cancel, the move is as
/// before: unnamed, at its inputs and nonces.
fn named_exit(held: &MoveRecord, version: &PlatformVersion) -> bool {
    held.kind.leaves_no_document() || uncancellable(held, version)
}

/// The cancel of the held withdrawal or contact payout `of` (#762): one
/// proved read with rule 5, the held record's inputs at their nonces, each
/// giving what it gave the record, the fee from the one output, to the
/// wallet's Platform receive address; beside a cancel of `of` that holds,
/// that cancel again on its own terms. Refused unless `of` holds and is
/// answered, beside no other hold at its key that leaves no document.
pub(crate) async fn cancel_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    of: &str,
) -> Result<PlatformCancelQuote, CreditsError> {
    let network = session.vault.network();
    let moves = Store::of(session, wallet_id)?.moves().await?;
    new_cancel_open_for(session, network, &moves, of)?;
    let pool = pool(wallet).await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    let held = (moves.iter())
        .find(|m| m.id == of && m.kind.withdraws() && m.holds() && !m.reached(&seen))
        .ok_or(CreditsError::QuoteChanged)?;
    // As the cancel will refuse it (#643).
    behind(&moves, &seen)?;
    // As the cancel will decide: nothing pending, and it follows only
    // withdrawals at that key.
    if let Some(p) = (moves.iter()).find(|m| m.state == PlatformActivityState::Pending) {
        return Err(CreditsError::MovePending { id: p.id.clone() });
    }
    // A cancel of it that holds is offered again as it was signed: its
    // exact re-send, whatever the fee or the receive address is now.
    let resend = held.held_cancel(&moves);
    check_cancel_links(&moves, held, resend)?;
    let at_key = |m: &MoveRecord| {
        m.key() == held.key()
            && (m.kind.withdraws() || resend.is_some_and(|c| c.terms() == m.terms()))
    };
    if let Some(h) = (moves.iter()).find(|m| m.holds() && m.id != held.id && !at_key(m)) {
        return Err(CreditsError::MovePending { id: h.id.clone() });
    }
    let (planned, to) = match resend {
        Some(c) => (
            c.replan(&Limits::transfer_at(net.version()))
                .ok_or(PlatformError::Unavailable)?,
            c.to.clone(),
        ),
        None => (
            cancel_plan(held, &Limits::transfer_at(net.version()))?,
            next_receive_address(session, wallet, network)
                .await?
                .address,
        ),
    };
    let credits = planned.may_lose();
    Ok(PlatformCancelQuote {
        of: held.id.clone(),
        credits,
        fee_credits: planned.fee,
        to,
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: credits,
        },
    })
}

fn check_cancel_links(
    moves: &[MoveRecord],
    held: &MoveRecord,
    resend: Option<&MoveRecord>,
) -> Result<(), CreditsError> {
    if held.link_conflict {
        return Err(CreditsError::MovePending {
            id: held.id.clone(),
        });
    }
    if resend.is_none() {
        let key = held.key();
        if let Some(conflict) = moves
            .iter()
            .find(|m| m.link_conflict && m.holds() && m.key() == key)
        {
            return Err(CreditsError::MovePending {
                id: conflict.id.clone(),
            });
        }
    }
    Ok(())
}

/// `DashPay::platform_cancel` (#762): the quote's cancel of `of` to `to`,
/// one of the wallet's own Platform addresses, under `grant`. Moved by
/// `run` as a move is, settled by the held record's document.
pub(crate) async fn cancel(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (of, to): (&str, &str),
    grant: &str,
) -> Result<PlatformSendOutcome, CreditsError> {
    let network = session.vault.network();
    held_exit_open_for(session, network, &records(session, wallet_id).await?)?;
    let address = parse(to.trim()).ok_or(PlatformError::InvalidArgument {
        detail: "not a Platform address of this network".into(),
    })?;
    if bech32m(&address, network) != to.trim() {
        return Err(PlatformError::InvalidArgument {
            detail: "not a Platform address of this network".into(),
        }
        .into());
    }
    let ask = (WithdrawAmount::All, Target::Cancel(address), Some(of), None);
    let (record, _) = run(net, session, wallet, wallet_id, ask, grant, None).await?;
    let row = record.activity();
    Ok(PlatformSendOutcome {
        id: record.id.clone(),
        credits: row.credits,
        amount_credits: record.given(),
        fee_from_amount: record.fee_from_output,
        to: row.to,
        state: record.state,
        may_land: row.may_land,
        fee_credits: row.fee_credits,
        estimated: row.estimated,
        unattributed: record.winner_unknown(),
    })
}

/// A contact payout's plan for `credits` and what the contact receives
/// (C-funding P13, P14), from one proved read under rule 5; refused beside
/// any record that holds, as the payout will be (C-routes §0).
pub(crate) async fn contact_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    credits: u64,
) -> Result<(Plan, u64), CreditsError> {
    let network = session.vault.network();
    let pool = pool(wallet).await?;
    let moves = Store::of(session, wallet_id)?.moves().await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    // As the payout will refuse it (#643).
    behind(&moves, &seen)?;
    payout_verified(&seen)?;
    if let Some(h) = (moves.iter()).find(|m| m.holds() && !m.reached(&seen)) {
        return Err(CreditsError::MovePending { id: h.id.clone() });
    }
    let version = net.version();
    let target = Target::Contact;
    let limits = target.limits(version)?;
    let amount = WithdrawAmount::Credits { credits };
    let planned = target.plan(&proved_balances(&pool, &seen, network), amount, &limits)?;
    let duffs = withdrawal::expected_duffs(planned.credits(), version)?;
    Ok((planned, duffs))
}

/// What [`super::incoming`] reads, as stored: the move records, the
/// `FromShielded` records and the baseline's balances.
pub(crate) async fn incoming_records(
    session: &NetworkSession,
    wallet_id: WalletId,
) -> Result<(Vec<MoveRecord>, Vec<FromShieldedRecord>, Option<Snapshot>), PlatformError> {
    let store = Store::of(session, wallet_id)?;
    let moves = store.moves().await?;
    let shielded = store.shielded_records().await?;
    let baseline = store.baseline().await?.map(|b| b.balances);
    Ok((moves, shielded, baseline))
}

/// The cached balances [`balance`] reads, by bech32m.
pub(crate) async fn cached_balances(wallet: &PlatformWallet, network: Network) -> Snapshot {
    (cached(wallet).await.into_iter())
        .map(|(a, c)| (bech32m(&a, network), c))
        .collect()
}

/// The wallet's move records as stored.
pub(crate) async fn records(
    session: &NetworkSession,
    wallet_id: WalletId,
) -> Result<Vec<MoveRecord>, PlatformError> {
    Store::of(session, wallet_id)?.moves().await
}

/// `DashPay::platform_send_quote`.
pub(crate) async fn send_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (to, amount, retry_of): (&str, WithdrawAmount, Option<&str>),
) -> Result<PlatformSendQuote, CreditsError> {
    let network = session.vault.network();
    retry_open(session, wallet_id, (to, amount, retry_of)).await?;
    let pool = pool(wallet).await?;
    let address = recipient(network, to, &pool)
        .map_err(|reason| CreditsError::RecipientInvalid { reason })?;
    let version = net.sends_version().await;
    sends_active(version)?;
    let moves = Store::of(session, wallet_id)?.moves().await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    let target = Target::Platform(address, None);
    let limits = target.limits(version)?;
    let to = bech32m(&address, network);
    let balances = proved_balances(&pool, &seen, network);
    // As the send will decide, before anything is asked of the user: a
    // move or send that may still execute refuses this one, unless this is
    // its exact retry. A retry the host names stays that send's retry
    // whatever it became (one that landed is answered, never paid again).
    let held = match retry_of {
        Some(id) => Some(retried(&moves, id, (&to, amount))?),
        None => moves.iter().find(|m| m.holds()),
    };
    // As the send will refuse it (#643). A retry of a send that landed, or can
    // no longer, is answered and never signed, whatever the read shows.
    if held.is_none_or(MoveRecord::holds) {
        behind(&moves, &seen)?;
    }
    let (planned, retry_of) = match held {
        Some(h) if retry_of.is_some() || h.retried_by(&to, amount) => {
            if h.state == PlatformActivityState::Pending && !h.reached(&seen) {
                return Err(CreditsError::MovePending { id: h.id.clone() });
            }
            let planned = h.replan(&limits).ok_or(PlatformError::Unavailable)?;
            (planned, Some(h.id.clone()))
        }
        Some(h) if !h.reached(&seen) => {
            return Err(CreditsError::MovePending { id: h.id.clone() });
        }
        _ => {
            let planned = target.plan(&balances, amount, &limits)?;
            // As the send will decide: a new send whose inputs could not
            // pay their own "Move to Dash wallet" is refused (#762).
            exit_possible(&planned, &balances, version)?;
            (planned, None)
        }
    };
    let credits = planned.may_lose();
    let operation = session.platform.send_ops.issue(SendOp {
        wallet: wallet_id,
        to: to.clone(),
        amount,
        retry_of: retry_of.clone(),
        credits,
        grant: None,
        plan: planned.clone(),
    });
    Ok(PlatformSendQuote {
        credits,
        amount_credits: planned.credits(),
        fee_credits: planned.fee,
        fee_source_credits: (!planned.fee_from_output).then_some(planned.reserve),
        fee_source: (!planned.fee_from_output).then(|| bech32m(&planned.fee_source, network)),
        fee_from_amount: planned.fee_from_output,
        to,
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: credits,
        },
        operation,
        retry_of,
    })
}

/// `DashPay::platform_shield_quote` past the pool's gates, at their
/// `version`: one proved read with rule 5, the records it settles, the
/// hold, then the shield's plan (C-routes C1-4, C1-6, C1-11), as
/// [`shield`] plans it.
pub(crate) async fn shield_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (version, amount): (&PlatformVersion, WithdrawAmount),
) -> Result<PlatformShieldQuote, CreditsError> {
    shield_open(version)?;
    let network = session.vault.network();
    let pool = pool(wallet).await?;
    let mut moves = Store::of(session, wallet_id)?.moves().await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    // A shield signs no other record's terms, so any hold refuses it, as
    // the shield will decide it: settled by this read and its evidence.
    settle_by_evidence(session, net, &mut moves, &seen).await;
    if let Some(h) = moves.iter().find(|m| m.holds()) {
        return Err(CreditsError::MovePending { id: h.id.clone() });
    }
    behind(&moves, &seen)?;
    let limits = Limits::shield_at(version)?;
    let balances = proved_balances(&pool, &seen, network);
    let planned = shield_plan(&balances, amount, &limits)?;
    exit_possible(&planned, &balances, version)?;
    let shares = (planned.inputs.iter()).map(|(a, c)| (*a, (0, *c)));
    let inputs = (shield_claims(shares.collect(), planned.fee).into_iter())
        .map(|(a, (_, credits))| PlatformAddressRow {
            address: bech32m(&a, network),
            credits,
        })
        .collect();
    let debit = planned.may_lose();
    Ok(PlatformShieldQuote {
        credits: planned.credits(),
        pool_fee_credits: planned.fee,
        fee_reserve_credits: limits.keep(1),
        debit_credits: debit,
        inputs,
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: debit,
        },
    })
}

/// A shield from the addresses is gated by Platform's protocol version
/// alone, on every network mainnet included: address funds and the
/// shielded pool both active.
pub(crate) fn shield_open(version: &PlatformVersion) -> Result<(), CreditsError> {
    sends_active(version)?;
    shielded_pool::active(version.protocol_version)?;
    Ok(())
}

/// `DashPay::platform_shield` past the pool's gates (C-routes C1a): a move
/// to the wallet's own shielded payment address `to` under the move lock,
/// recorded before signing and settled by its inputs' proved nonces, never
/// by Platform's answer. Its bundle is proved, and refused by Platform's
/// structure check, before the grant is redeemed.
pub(crate) async fn shield(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (amount, to): (WithdrawAmount, [u8; 43]),
    grant: &str,
) -> Result<PlatformShieldOutcome, CreditsError> {
    shield_open(net.sends_version().await)?;
    let ask = (amount, Target::Shielded(to), None, None);
    let (record, _) = run(net, session, wallet, wallet_id, ask, grant, None).await?;
    let row = record.activity();
    Ok(PlatformShieldOutcome {
        id: record.id.clone(),
        credits: record.given(),
        fee_credits: row.fee_credits,
        state: record.state,
        may_land: row.may_land,
    })
}

/// The mainnet flag of the Platform addresses' own funds paths: their
/// receive address, a send from them, a move to the Dash wallet, an add
/// from the Dash wallet and a top-up of an identity from them. On every
/// network; below the protocol version with address funds
/// ([`sends_active`]) each is refused on every network all the same.
pub(crate) const PLATFORM_ADDRESS_SENDS: &str = "platform_address_sends";

/// Whether [`PLATFORM_ADDRESS_SENDS`] is on for mainnet in this build (on
/// since #1873). Turned off, every new send, move, add, top-up and receive
/// address is refused on mainnet again, and only what settles, exits or
/// retries a move signed before runs there. Shielded → Platform is not under
/// it: it spends no address nonce, and what it pays in leaves again by
/// Platform → Shielded, which only Platform's protocol version gates.
pub(crate) const ADDRESS_SENDS_ON_MAINNET: bool = true;

/// A transfer of an identity's credits to the Platform addresses. Off on
/// mainnet by default until #1068 is fixed (can be overridden from Settings
/// via [`crate::ExperimentalFeature::IdentityToPlatformAddresses`]): an App
/// Connect approval that ends `NotConfirmed` keeps no reservation of the nonce
/// it signed at, so a transfer from the same identity can sign at that nonce
/// and be reported landed when the approval took it (`withdrawal::executed`).
/// The App Connect test
/// `mainnet_transfer_after_an_unconfirmed_approval_stays_off_until_1068`
/// checks that the default stays off on mainnet.
pub(crate) const IDENTITY_TO_PLATFORM_ADDRESSES: &str = "identity_to_platform_addresses";

/// Refused on mainnet while [`PLATFORM_ADDRESS_SENDS`] is off, or when
/// Settings overrides `PlatformAddressSends` off on this session.
pub(crate) fn address_sends_open_for(
    session: &NetworkSession,
    network: Network,
) -> Result<(), PlatformError> {
    if !session.feature_enabled_core(crate::ExperimentalFeature::PlatformAddressSends, network) {
        return Err(PlatformError::FeatureOff {
            feature: PLATFORM_ADDRESS_SENDS.into(),
        });
    }
    Ok(())
}

/// [`address_sends_open_for`], or, with the flag off, a record of `moves`
/// that holds the addresses: a move signed before, which only its exit
/// (a move at its very inputs and nonces) or its exact retry may follow.
fn held_exit_open_for(
    session: &NetworkSession,
    network: Network,
    moves: &[MoveRecord],
) -> Result<(), PlatformError> {
    match address_sends_open_for(session, network) {
        Err(_) if moves.iter().any(MoveRecord::holds) => Ok(()),
        open => open,
    }
}

/// [`address_sends_open_for`] for a cancel of `of`: with the flag off no new
/// cancel is offered, only a held cancel of `of` again on its own terms;
/// the held record waits for its document.
fn new_cancel_open_for(
    session: &NetworkSession,
    network: Network,
    moves: &[MoveRecord],
    of: &str,
) -> Result<(), PlatformError> {
    let resend = (moves.iter()).any(|m| m.cancel_of.as_deref() == Some(of) && m.holds());
    match address_sends_open_for(session, network) {
        Err(_) if resend => Ok(()),
        open => open,
    }
}

/// [`address_sends_open_for`], or, with the flag off, a send that `retry_of`
/// names as the exact retry (the same recipient and amount) of a stored
/// send that still holds; read from the local store only.
async fn retry_open(
    session: &NetworkSession,
    wallet_id: WalletId,
    (to, amount, retry_of): (&str, WithdrawAmount, Option<&str>),
) -> Result<(), CreditsError> {
    let network = session.vault.network();
    let Err(off) = address_sends_open_for(session, network) else {
        return Ok(());
    };
    let Some(id) = retry_of else {
        return Err(off.into());
    };
    let to = parse(to.trim()).map(|a| bech32m(&a, network));
    let moves = Store::of(session, wallet_id)?.moves().await?;
    let exact = (moves.iter()).find(|m| m.id == id).is_some_and(|m| {
        m.kind == MoveKind::Transfer
            && m.cancel_of.is_none()
            && m.holds()
            && to.as_deref().is_some_and(|to| m.retried_by(to, amount))
    });
    if exact { Ok(()) } else { Err(off.into()) }
}

/// `DashPay::top_up_from_platform_quote` (C-routes C3-2, C3-3): the
/// identity one of the wallet's own, address funds active, one proved read
/// with rule 5, the hold, and the input-0 plan with the top-up's band.
pub(crate) async fn top_up_quote(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (identity, amount): (&str, WithdrawAmount),
) -> Result<TopUpFromPlatformQuote, CreditsError> {
    address_sends_open_for(session, session.vault.network())?;
    let id = parse_identity(identity)?;
    withdrawal::own(wallet, id).await?;
    let version = net.sends_version().await;
    sends_active(version)?;
    let network = session.vault.network();
    let pool = pool(wallet).await?;
    let mut moves = Store::of(session, wallet_id)?.moves().await?;
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves).await?;
    // A top-up signs no other record's terms, so any hold refuses it, as
    // the submit will decide it: settled by this read and its evidence.
    settle_by_evidence(session, net, &mut moves, &seen).await;
    if let Some(h) = moves.iter().find(|m| m.holds()) {
        return Err(CreditsError::MovePending { id: h.id.clone() });
    }
    behind(&moves, &seen)?;
    let limits = Limits::top_up_at(version);
    let balances = proved_balances(&pool, &seen, network);
    let planned = top_up_plan(&balances, amount, &limits)?;
    exit_possible(&planned, &balances, version)?;
    let debit = planned.may_lose();
    Ok(TopUpFromPlatformQuote {
        credits: planned.credits(),
        fee_credits: planned.fee,
        debit_credits: debit,
        inputs: (planned.inputs.iter())
            .map(|(a, c)| PlatformAddressRow {
                address: bech32m(a, network),
                credits: *c,
            })
            .collect(),
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: debit,
        },
    })
}

/// The quote's input 0 (`TopUpFromPlatformQuote::inputs`), as the plan
/// whose fee source and claim the top-up must keep.
fn quoted_fee_input(row: &PlatformAddressRow) -> Result<Plan, CreditsError> {
    let source = parse(&row.address).ok_or_else(|| PlatformError::InvalidArgument {
        detail: "the quoted fee input is not a Platform address".into(),
    })?;
    Ok(Plan {
        inputs: BTreeMap::from([(source, row.credits)]),
        fee_source: source,
        fee: 0,
        reserve: 0,
        fee_from_output: false,
    })
}

/// `DashPay::top_up_from_platform` (C-routes C3-2 to C3-5, C3-9): the
/// money gate on the identity, its write lock, then a move to it under
/// the move lock, recorded before signing and settled by its inputs'
/// proved nonces, never by the identity's answered balance. With
/// `fee_input` (the quote's input 0) a plan with another fee source or
/// claim is `credits.quote_changed`, before the grant is redeemed.
pub(crate) async fn top_up(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (identity, amount, fee_input): (&str, WithdrawAmount, Option<&PlatformAddressRow>),
    grant: &str,
) -> Result<TopUpFromPlatformOutcome, CreditsError> {
    address_sends_open_for(session, session.vault.network())?;
    let quoted = fee_input.map(quoted_fee_input).transpose()?;
    let id = parse_identity(identity)?;
    withdrawal::own(wallet, id).await?;
    (session.money_gate(Subject::Identity(wallet_id, id)).await)
        .map_err(|refusal| CreditsError::from(refusal.platform()))?;
    let _refresh = session.after_spend(wallet_id, id);
    let locks = identity_locks(wallet_id, id);
    let _write = locks.write.lock().await;
    let (_, me) = withdrawal::own(wallet, id).await?;
    sends_active(net.sends_version().await)?;
    let ask = (amount, Target::Identity(&me), None, quoted.as_ref());
    let (record, balance) = run(net, session, wallet, wallet_id, ask, grant, None).await?;
    let row = record.activity();
    Ok(TopUpFromPlatformOutcome {
        id: record.id.clone(),
        credits: record.given(),
        fee_credits: row.fee_credits,
        state: record.state,
        may_land: row.may_land,
        balance,
    })
}

/// `DashPay::move_to_core` (module doc).
pub(crate) async fn move_to_core(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (amount, (to, purpose), exit_of): (WithdrawAmount, (&str, super::MovePurpose), Option<&str>),
    grant: &str,
) -> Result<MoveToCoreOutcome, CreditsError> {
    session.check_move(wallet_id, purpose).await?;
    held_exit_open_for(
        session,
        session.vault.network(),
        &records(session, wallet_id).await?,
    )?;
    sends_active(net.sends_version().await)?;
    let (record, _) = run(
        net,
        session,
        wallet,
        wallet_id,
        (amount, Target::Core(to, purpose), exit_of, None),
        grant,
        None,
    )
    .await?;
    let row = record.activity();
    Ok(MoveToCoreOutcome {
        id: record.id.clone(),
        credits: row.credits,
        expected_duffs: row.expected_duffs,
        to: row.to,
        state: record.state,
        pending_dispatch: row.pending_dispatch,
        fee_credits: row.fee_credits,
        unattributed: record.winner_unknown(),
    })
}

/// `DashPay::platform_send` (module doc): the quoted `operation`, as
/// `move_to_core` moves, to the Platform address its quote checked.
pub(crate) async fn send(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    operation: &str,
    grant: &str,
    tip: Option<&super::TipBinding>,
) -> Result<PlatformSendOutcome, CreditsError> {
    if !(session.platform.send_ops).retries(operation, wallet_id) {
        address_sends_open_for(session, session.vault.network())?;
    }
    let op = (session.platform.send_ops).take(operation, wallet_id, grant)?;
    let address = recipient(session.vault.network(), &op.to, &pool(wallet).await?)
        .map_err(|reason| CreditsError::RecipientInvalid { reason })?;
    sends_active(net.sends_version().await)?;
    let ask = (
        op.amount,
        Target::Platform(address, tip),
        op.retry_of.as_deref(),
        Some(&op.plan),
    );
    let (record, _) = run(net, session, wallet, wallet_id, ask, grant, None).await?;
    let row = record.activity();
    Ok(PlatformSendOutcome {
        id: record.id.clone(),
        credits: row.credits,
        amount_credits: record.given(),
        fee_from_amount: record.fee_from_output,
        to: row.to,
        state: record.state,
        may_land: row.may_land,
        fee_credits: row.fee_credits,
        estimated: row.estimated,
        unattributed: record.winner_unknown(),
    })
}

/// What a send naming the held send `retry_of` (its quote's exact retry)
/// does, under the wallet's lock after the read settled the records:
/// `Ok(Some)` the record whose settled outcome it answers, signing
/// nothing; `Ok(None)` re-sign it; else refused.
fn retry_decision<'m>(
    moves: &'m [MoveRecord],
    retry_of: &str,
    ask: (&str, WithdrawAmount),
) -> Result<Option<&'m MoveRecord>, CreditsError> {
    let held = retried(moves, retry_of, ask)?;
    match held.state {
        PlatformActivityState::Done => Ok(Some(held)),
        PlatformActivityState::Pending => Err(CreditsError::MovePending {
            id: held.id.clone(),
        }),
        _ if held.holds() => Ok(None),
        // Its identical retry executed in its place, or it never can.
        _ => Ok(Some(
            (moves.iter())
                .find(|m| {
                    m.state == PlatformActivityState::Done
                        && !m.on_old_chain()
                        && m.key() == held.key()
                        && m.terms() == held.terms()
                })
                .unwrap_or(held),
        )),
    }
}

/// The send `id` that a send of `amount` to `to` retries: refused when there
/// is none or that is not its exact retry.
fn retried<'m>(
    moves: &'m [MoveRecord],
    id: &str,
    (to, amount): (&str, WithdrawAmount),
) -> Result<&'m MoveRecord, CreditsError> {
    let held = (moves.iter().find(|m| m.id == id)).ok_or(PlatformError::InvalidArgument {
        detail: "no send has that id".into(),
    })?;
    if !held.retried_by(to, amount) {
        return Err(PlatformError::InvalidArgument {
            detail: "not that send's retry: the same address and amount".into(),
        }
        .into());
    }
    Ok(held)
}

/// One move to `target` (module doc, Moves); the record as it stands when
/// the call returns, and a top-up's answered identity balance. `named`: the
/// held send a send retries, or the held top-up a move is the exit of.
/// `contact`: a contact payout's leg (`Target::Contact` only), which
/// reserves and claims its address and writes its payout row after the
/// lease and before the record (C-funding P2).
pub(crate) async fn run(
    net: &impl MoveNet,
    session: &Arc<NetworkSession>,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
    (amount, target, named, quoted): (WithdrawAmount, Target<'_>, Option<&str>, Option<&Plan>),
    grant: &str,
    mut contact: Option<&mut super::contact_payout::ContactLeg>,
) -> Result<(MoveRecord, Option<u64>), CreditsError> {
    if matches!(target, Target::Contact) != contact.is_some() {
        return Err(PlatformError::Internal {
            detail: "a contact payout is the contact target with its leg".into(),
        }
        .into());
    }
    let lock = wallet_lock(wallet_id);
    // The waits for an answer end with the move's check, and the lock with them.
    let _one = (while_checked(lock.lock()).await).ok_or(PlatformError::Cancelled)?;
    let network = session.vault.network();
    let store = Store::of(session, wallet_id)?;
    let mut moves = store.moves().await?;
    let pool = pool(wallet).await?;
    // Settled before the read, so a record done here is never expired by
    // a read taken before it executed.
    let (mut shielded, _) = from_shielded(session, wallet_id, &store).await?;
    // Rule 5 and the one read every decision below rests on.
    let seen = read_to_plan(session, net, wallet_id, covered(&pool, &moves), &moves);
    let seen = (while_checked(seen).await).unwrap_or(Err(PlatformError::Cancelled))?;
    let mut funds = store.funds().await?;
    let held = fund_holds(session, wallet_id);
    let proofs = async {
        let evidence = exits(session, net, &moves, &seen).await;
        (evidence, documents(session, net, &moves, &seen).await)
    };
    let (evidence, docs) = (while_checked(proofs).await).ok_or(PlatformError::Cancelled)?;
    let records = (&mut moves[..], &mut funds[..], &mut shielded[..]);
    if observe(&store, records, held, (&seen, &evidence, &docs), false).await? {
        session
            .hub
            .pump
            .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
    }
    super::contact_payout::settled(session, wallet_id, &moves).await;
    let version = net.version();
    let limits = target.limits(version)?;
    let balances = proved_balances(&pool, &seen, network);
    // With the flag off only a held move's exit or a held send's exact
    // retry signs: anything else is the flag's refusal, never a new plan.
    let off = matches!(
        target,
        Target::Core(..) | Target::Platform(..) | Target::Cancel(_)
    ) && address_sends_open_for(session, network).is_err();
    let flag = || {
        CreditsError::from(PlatformError::FeatureOff {
            feature: PLATFORM_ADDRESS_SENDS.into(),
        })
    };
    // A retry of a send that landed pays nothing and signs nothing.
    if let (Target::Platform(to, _), Some(id)) = (target, named) {
        match retry_decision(&moves, id, (&bech32m(&to, network), amount)) {
            Ok(Some(_)) | Err(CreditsError::Platform(PlatformError::InvalidArgument { .. }))
                if off =>
            {
                return Err(flag());
            }
            Ok(Some(settled)) => return Ok((settled.clone(), None)),
            Ok(None) => {}
            Err(e) => return Err(e),
        }
    }
    // A move that may still execute: the next one draws from its inputs only,
    // so it signs at the same nonces (checked below); a send beside it is
    // only its exact retry.
    let retry_of = named.filter(|_| matches!(target, Target::Platform(..)));
    let exit_of = named.filter(|_| matches!(target, Target::Core(..)));
    let cancel_of = named.filter(|_| matches!(target, Target::Cancel(_)));
    // The exit's quote was planned beside that record: once it no longer
    // holds, or its quote would no longer name it, this is not the move
    // Confirm showed, whatever else holds now, and a lagging read does not
    // hide that. A move to Core exits a held top-up, send or cancel, or a
    // withdrawal or payout that has no cancel ([`named_exit`]; C3-9, #762,
    // #1006); a cancel, a held withdrawal or payout, whose document says
    // which of the two executed.
    let exits_kind = |m: &MoveRecord| match target {
        Target::Cancel(_) => m.kind.withdraws(),
        _ => named_exit(m, version),
    };
    let exited = match exit_of.or(cancel_of) {
        Some(id) => Some(
            (moves.iter())
                .find(|m| m.id == id && exits_kind(m) && m.holds())
                .ok_or_else(|| {
                    // Still held, its cancel available again: a fresh quote
                    // moves beside it unnamed (#1006).
                    let cancellable = exit_of.is_some()
                        && (moves.iter()).any(|m| m.id == id && m.holds() && m.kind.withdraws());
                    if off && !cancellable {
                        flag()
                    } else {
                        CreditsError::QuoteChanged
                    }
                })?,
        ),
        None => None,
    };
    // Every spend that may sign, before anything is planned (#533).
    behind(&moves, &seen)?;
    if contact.is_some() {
        payout_verified(&seen)?;
    }
    let (held, planned) = match (target, named) {
        (Target::Platform(..), Some(id)) => {
            let held = (moves.iter()).find(|m| m.id == id);
            let planned =
                (held.and_then(|h| h.replan(&limits))).ok_or(PlatformError::Unavailable)?;
            (held, planned)
        }
        _ => {
            if let Some(pending) =
                (moves.iter()).find(|m| m.state == PlatformActivityState::Pending)
            {
                return Err(CreditsError::MovePending {
                    id: pending.id.clone(),
                });
            }
            // A held cancel is exited only by a move named its exit, or the
            // exit of its identical re-send (#1006), and a cancel of a record
            // that has one holding is only its exact re-send, as the quotes
            // offer them.
            let cancel = (moves.iter()).find(|m| {
                m.cancel_of.is_some()
                    && m.holds()
                    && match target {
                        Target::Core(..) => {
                            !exited.is_some_and(|e| resends(e, m)) && !m.reached(&seen)
                        }
                        Target::Cancel(to) => {
                            m.cancel_of.as_deref() == cancel_of && m.to != bech32m(&to, network)
                        }
                        _ => false,
                    }
            });
            if let Some(c) = cancel {
                return Err(CreditsError::MovePending { id: c.id.clone() });
            }
            // A withdrawal or payout with no cancel is exited only by a move
            // named its exit, as its quote names it (#1006): unnamed, this
            // is not the move Confirm showed.
            if let (Target::Core(..), None) = (target, exit_of)
                && beside(&moves, &seen).is_some_and(|h| uncancellable(h, version))
            {
                return Err(CreditsError::QuoteChanged);
            }
            if let (Target::Core(to, _), Some(c)) = (target, exited)
                && c.cancel_of.is_some()
                && let Ok(script) = withdrawal::destination(network, to)
                && paid_at(&moves, c).any(|paid| {
                    (withdrawal::destination(network, paid))
                        .is_ok_and(|s| s.as_bytes() == script.as_bytes())
                })
            {
                return Err(CreditsError::QuoteChanged);
            }
            let held = exited.or_else(|| moves.iter().find(|m| m.holds()));
            // The hold may have settled since the entry's check: with the
            // flag off nothing new is planned, granted or signed.
            if held.is_none() && off {
                return Err(flag());
            }
            if let (
                Target::Platform(..) | Target::Contact | Target::Identity(_) | Target::Shielded(_),
                Some(h),
            ) = (target, held)
            {
                // A new send: the hold came after its quote. A contact
                // payout, a top-up or a shield signs no other record's
                // terms (C-routes §0, C1-7, C3-9).
                return Err(CreditsError::MovePending { id: h.id.clone() });
            }
            let planned = match (target, exited) {
                (Target::Cancel(_), Some(h)) => {
                    // Its inputs still carry what they gave the held
                    // record while its nonces are unused; less, and it
                    // executed: not the cancel Confirm showed.
                    let short = (h.inputs.iter()).any(|i| {
                        parse(&i.address)
                            .is_none_or(|a| balances.get(&a).copied().unwrap_or(0) < i.credits)
                    });
                    if short {
                        return Err(CreditsError::QuoteChanged);
                    }
                    // Re-sent, it signs that cancel's terms, at any protocol
                    // version: of equal terms, whichever executes pays the
                    // same.
                    let resend = h.held_cancel(&moves);
                    check_cancel_links(&moves, h, resend)?;
                    match resend {
                        Some(c) => c.replan(&limits).ok_or(PlatformError::Unavailable.into()),
                        None if off => Err(flag()),
                        None => Ok(cancel_plan(h, &limits)?),
                    }
                }
                _ => plan_beside(&target, balances.clone(), amount, &limits, held, network),
            }
            .map_err(|e| match e {
                // The exit sends its quoted amount: inputs that no
                // longer carry it are not the move Confirm showed.
                CreditsError::Platform(PlatformError::InsufficientCredits { .. })
                    if exited.is_some() =>
                {
                    CreditsError::QuoteChanged
                }
                e => e,
            })?;
            let planned = match (target, quoted) {
                (Target::Identity(_), Some(q)) if !q.takes_fee_as(&planned) => {
                    top_up_plan_as(&balances, amount, &limits, q).unwrap_or(planned)
                }
                _ => planned,
            };
            // A new send or a top-up signs the fee its Confirm showed or
            // nothing: the read since the quote may pick another fee source.
            if quoted.is_some_and(|q| !q.takes_fee_as(&planned)) {
                return Err(CreditsError::QuoteChanged);
            }
            // Everything is planned anew here: no other figures than those
            // that were approved, whether the balance grew or fell.
            amount.check_quoted(planned.credits(), planned.may_lose())?;
            if let (Target::Platform(..), WithdrawAmount::All, Some(q)) = (target, amount, quoted)
                && !q.comes_to(&planned)
            {
                return Err(CreditsError::QuoteChanged);
            }
            (held, planned)
        }
    };
    // A top-up, a shield or a new send whose inputs could not pay their own
    // "Move to Dash wallet" would hold them with no way out (C1-7, C3-9,
    // #762).
    if matches!(target, Target::Identity(_) | Target::Shielded(_))
        || (matches!(target, Target::Platform(..)) && retry_of.is_none())
    {
        exit_possible(&planned, &balances, version)?;
    }
    // A cancel pays one of the wallet's own addresses, never one it spends.
    if let Target::Cancel(to) = target
        && (!pool.contains_key(&to) || planned.inputs.contains_key(&to))
    {
        return Err(PlatformError::InvalidArgument {
            detail: "a cancel pays one of this wallet's other Platform addresses".into(),
        }
        .into());
    }
    let mut inputs = BTreeMap::new();
    for (address, credits) in &planned.inputs {
        let nonce = seen
            .nonce(&bech32m(address, network))
            .ok_or(PlatformError::Unavailable)?;
        let next = nonce.checked_add(1).ok_or(PlatformError::Unavailable)?;
        inputs.insert(*address, (next, *credits));
    }
    let (to, expected_duffs) = match target {
        Target::Core(to, _) => (
            to.to_owned(),
            withdrawal::expected_duffs(planned.credits(), version)?,
        ),
        Target::Platform(address, _) | Target::Cancel(address) => (bech32m(&address, network), 0),
        // The leg names the address once it is reserved.
        Target::Contact => (
            String::new(),
            withdrawal::expected_duffs(planned.credits(), version)?,
        ),
        Target::Identity(identity) => (identity.id().to_string(Encoding::Base58), 0),
        Target::Shielded(to) => (
            (dpp::address_funds::OrchardAddress::from_raw_bytes(&to))
                .map_err(|_| PlatformError::Unavailable)?
                .to_bech32m_string(network),
            0,
        ),
    };
    let at = format!("{}-{}", seen.height, moves.len());
    // The exit of a held send or cancel carries its link (#762, #1006).
    let exit_of_send = (exit_of.and(exited))
        .filter(|h| h.kind == MoveKind::Transfer)
        .map(|h| h.id.clone());
    let mut id = match (&exit_of_send, cancel_of) {
        (Some(of), _) => way_out_id(Link::Exit, of, &at),
        (None, Some(of)) => way_out_id(Link::Cancel, of, &at),
        (None, None) => format!("move-{at}"),
    };
    // A payout's row may outlive a record never written (P6), and a reference
    // is never reused.
    if matches!(target, Target::Contact) {
        id = format!("{id}-{:016x}", rand::random::<u64>());
    }
    // A held payment can be retried from history or a fresh form after a restart.
    let tip = if let Target::Platform(_, supplied) = target {
        let original = held.and_then(|h| h.tip.as_ref());
        if original.is_some() && supplied.is_some() && original != supplied {
            return Err(CreditsError::TipChanged);
        }
        let binding = original.or(supplied);
        if let Some(recipient) = binding
            && net
                .platform_tip(session, recipient)
                .await
                .map_err(|_| CreditsError::TipChanged)?
                .as_deref()
                != Some(to.as_str())
        {
            return Err(CreditsError::TipChanged);
        }
        binding.cloned()
    } else {
        None
    };
    let mut record = MoveRecord {
        tip,
        id,
        kind: target.kind(),
        inputs: (inputs.iter())
            .map(|(a, (nonce, credits))| {
                let address = bech32m(a, network);
                MoveInput {
                    before: seen.credits(&address).unwrap_or(0),
                    address,
                    nonce: *nonce,
                    credits: *credits,
                    fee_source: !planned.fee_from_output && *a == planned.fee_source,
                    unseen: 0,
                }
            })
            .collect(),
        credits: planned.may_lose(),
        fee_credits: planned.fee,
        expected_duffs,
        to,
        fee_from_output: planned.fee_from_output,
        at: unix_now(),
        state: PlatformActivityState::Pending,
        signed: false,
        answered: false,
        // Until a definitive refusal says otherwise, it may be signed and
        // may execute: so it is recorded, and so a restart reads it.
        can_land: true,
        seen_at: None,
        fee_taken: None,
        group: None,
        unattributed: false,
        version: Some(version.protocol_version),
        rule: HOLD_RULE,
        cancel_of: cancel_of.map(str::to_owned),
        exit_of: exit_of_send,
        link_conflict: false,
    };
    // A move `failed` by height may still execute: only one at its very
    // inputs and nonces may follow it, and when either pays a Platform
    // address only its exact retry, so whichever of the two lands pays what
    // the user asked, once. Two exits differ (#762), each settled by a
    // withdrawal's document: the named "Move to Dash wallet" of a held
    // send or cancel (#1006), and the cancel of a held withdrawal or
    // payout. Never a cancel beside a send or a top-up: neither leaves a
    // document to tell them apart. The named exit follows its transfer and
    // that one's identical retries or re-sends only, so the key keeps one
    // member that leaves no document.
    let follows = |h: &MoveRecord| exited.is_some_and(|e| resends(e, h));
    let blocks = |h: &&MoveRecord| {
        if h.key() != record.key() {
            return true;
        }
        if h.terms() == record.terms() {
            return false;
        }
        match (h.kind, record.kind) {
            (MoveKind::Transfer, MoveKind::ToCore) => !follows(h),
            (MoveKind::ToCore | MoveKind::ToContact, MoveKind::Transfer) => cancel_of.is_none(),
            (MoveKind::Transfer, _) | (_, MoveKind::Transfer) => true,
            _ => false,
        }
    };
    if exit_of.or(cancel_of).is_some() && held.is_some_and(|h| h.key() != record.key()) {
        return Err(if off {
            flag()
        } else {
            CreditsError::QuoteChanged
        });
    }
    let mut others = moves.iter().filter(|m| {
        m.holds() && (matches!(target, Target::Core(..)) || cancel_of.is_some_and(|id| m.id != id))
    });
    if let Some(held) = held.filter(blocks).or_else(|| others.find(blocks)) {
        // A held send has no exit but its retry: it holds as before.
        if off && (retry_of.is_some() || held.kind != MoveKind::Transfer) {
            return Err(flag());
        }
        return Err(CreditsError::MovePending {
            id: held.id.clone(),
        });
    }
    let mut script = match target {
        Target::Core(to, _) => match own_core_destination(session, wallet_id, network, to).await {
            Err(PlatformError::InvalidArgument { .. }) if off => return Err(flag()),
            script => Some(script?),
        },
        Target::Platform(..)
        | Target::Cancel(_)
        | Target::Contact
        | Target::Identity(_)
        | Target::Shielded(_) => None,
    };
    let output = (script.as_ref(), planned.credits());
    let proved_version = (session.platform.enabled())
        .then(|| session.platform.protocol.observed())
        .flatten();
    if matches!(target, Target::Core(..)) {
        super::shielded::move_progress::advance(crate::MoveStage::BuildPlatformWithdrawal);
    }
    // A shield's bundle is proved once, here, and that bundle is what the
    // call signs.
    let mut proved = match target {
        Target::Shielded(to) => {
            let claims = shield_claims(inputs.clone(), planned.fee);
            let proof = net.prove_shield(to, planned.credits(), claims, version);
            let built = super::shielded::move_progress::proving(proof).await;
            Some(built.map_err(|e| check_refusal(e, target.kind(), version, proved_version))?)
        }
        _ => {
            pre_check(
                target,
                &inputs,
                output,
                planned.fee_strategy(),
                version,
                proved_version,
            )
            .await?;
            None
        }
    };
    // The authority before anything is redeemed: a refusal keeps the grant.
    // A send pays someone else: only a fresh grant, redeemed into a lease
    // for this send alone, never a lease another action holds.
    let flow = match target {
        Target::Core(..) | Target::Identity(_) | Target::Cancel(_) | Target::Shielded(_) => {
            FlowKind::PlatformAddressMove
        }
        Target::Platform(..) => FlowKind::PlatformAddressSend,
        Target::Contact => FlowKind::ContactPayFromBalance,
    };
    let authority = match session.lease_for(&wallet_id, grant) {
        Some(lease) => {
            let lease = lease.map_err(PlatformError::from)?;
            let leased_flow = matches!(
                flow,
                FlowKind::PlatformAddressMove | FlowKind::ContactPayFromBalance
            );
            if !leased_flow || lease.flow() != flow {
                return Err(PlatformError::GrantInvalid.into());
            }
            NameAuthority::Lease(lease)
        }
        None => NameAuthority::Grant(grant.to_owned()),
    };
    check_credit_cap(session, wallet_id, &authority, record.credits).await?;
    let paths: BTreeMap<[u8; 20], DerivationPath> = (inputs.keys())
        .map(|a| match (a, pool.get(a)) {
            (PlatformAddress::P2pkh(hash), Some(path)) => Ok((*hash, path.clone())),
            _ => Err(PlatformError::Unavailable),
        })
        .collect::<Result<_, _>>()?;
    // Held until the grant is redeemed: no stop of the sync comes between.
    let admitted = match target {
        Target::Core(_, purpose) => session.admit_move(wallet_id, purpose).await?,
        _ => None,
    };
    let redeems = matches!(authority, NameAuthority::Grant(_));
    let lease = match authority {
        NameAuthority::Lease(lease) => lease,
        NameAuthority::Grant(grant) => session
            .begin_lease(wallet_id, flow, &[grant])
            .await
            .map_err(PlatformError::from)?,
    };
    let scanned = admitted.map(|(scanned, _)| scanned);
    let label = match target {
        Target::Core(..) => "move_to_core",
        Target::Platform(..) => "platform_send",
        Target::Contact => "contact_pay",
        Target::Identity(_) => "top_up_from_platform",
        Target::Cancel(_) => "platform_cancel",
        Target::Shielded(_) => "platform_shield",
    };
    let permit = write_permit(&lease, label, record.credits)?;
    let signer = match permit.platform_address_signer(paths) {
        Ok(signer) => signer,
        Err(e) => {
            permit.finish(false);
            return Err(PlatformError::from(e).into());
        }
    };
    // The contact's address, reserved, claimed and its payout row on disk
    // before the record (C-funding P2, P6).
    if let Some(leg) = contact.as_deref_mut() {
        match leg.claim(&mut record).await {
            Ok(to) => script = Some(to),
            Err(e) => {
                drop(signer);
                permit.finish(false);
                return Err(e);
            }
        }
    }
    // Recorded and read back before anything is signed.
    let recorded = match move_write(&record) {
        Ok(write) => store.commit(vec![write]).await,
        Err(e) => Err(e),
    };
    if let Err(e) = recorded {
        drop(signer);
        permit.finish(false);
        if let Some(leg) = contact.as_deref_mut() {
            leg.unrecorded(&record).await;
        }
        return Err(e.into());
    }
    // A rescan that began since the move was let go: nothing is signed, and the
    // record goes again.
    if let Some(scanned) = scanned
        && let Err(e) = session.still_scanned(wallet_id, scanned).await
    {
        drop(signer);
        permit.finish(false);
        let gone = vec![(format!("{MOVE_PREFIX}{}", record.id), None)];
        if let Err(e) = commit_outcome(&store, gone).await {
            tracing::warn!(id = %record.id, "removing a move that was not signed: {e}");
            // Kept as any move that ended unsigned: failed, holding nothing.
            record.state = PlatformActivityState::Failed;
            record.can_land = false;
            let kept = async { commit_outcome(&store, vec![move_write(&record)?]).await };
            if let Err(e) = kept.await {
                tracing::error!(id = %record.id, "a move that was not signed stays pending: {e}");
            }
        }
        session
            .hub
            .pump
            .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
        if redeems {
            session.give_back_unused(&lease, grant);
        }
        return Err(e.into());
    }
    session
        .hub
        .pump
        .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
    let strategy = planned.fee_strategy();
    let mut balance = None;
    let call = match (target, script) {
        (Target::Platform(address, _) | Target::Cancel(address), _) => {
            let output = (address, planned.credits());
            leased(
                &lease,
                net.transfer(inputs, output, strategy, (&signer, version)),
            )
            .await
        }
        (Target::Core(..) | Target::Contact, Some(script)) => {
            leased(
                &lease,
                net.withdraw(inputs, script, strategy, (&signer, version)),
            )
            .await
        }
        (Target::Core(..) | Target::Contact, None) => {
            unreachable!("a withdrawal has its destination")
        }
        (Target::Identity(identity), _) => {
            // dpp fixes the fee on input 0, the plan's fee source.
            let answered = leased(&lease, net.top_up(identity, inputs, (&signer, version))).await;
            answered.map(|b| balance = Some(b))
        }
        (Target::Shielded(_), _) => {
            let proved = proved
                .take()
                .expect("a shield's bundle is proved before the lease");
            leased(&lease, net.shield(proved, (&signer, version))).await
        }
    };
    // The testnet smoke's restart (release 0.1, review r2): the process
    // ends between the call and its outcome, as a crash would there.
    #[cfg(all(feature = "test-fund", debug_assertions))]
    if std::env::var_os("DW_TEST_EXIT_AFTER_MOVE_CALL").is_some() {
        tracing::warn!(id = %record.id, "DW_TEST_EXIT_AFTER_MOVE_CALL: exiting");
        std::process::exit(86);
    }
    let released = permit.signatures().released();
    drop(signer);
    permit.finish(call.is_ok());
    record.signed = released > 0;
    record.answered = call.is_ok();
    // Signed bytes may have reached a node, and a consensus error can be one
    // node's unproven answer: only evidence settles a signed move (P7, P8,
    // #471), never the call's error, whatever the version did since its
    // pre-check. Its exact re-send stays open.
    let cannot_land = released < record.inputs.len() as u64;
    if let Err(e) = &call {
        tracing::info!(id = %record.id, cannot_land, "a move's call failed: {e}");
    }
    moves.push(record);
    let at = moves.len() - 1;
    if cannot_land {
        moves[at].state = PlatformActivityState::Failed;
        moves[at].can_land = false;
    } else {
        if matches!(target, Target::Core(..)) {
            super::shielded::move_progress::advance(crate::MoveStage::ConfirmPlatformWithdrawal);
        }
        // Done only on its proved nonces, whatever the call answered.
        let signed = moves[at].inputs.iter().filter_map(|i| parse(&i.address));
        match read(session, net, wallet_id, signed.collect(), None).await {
            Ok(after) => {
                settle_by_evidence(session, net, &mut moves, &after).await;
            }
            Err(e) => tracing::info!(id = %moves[at].id, "reading a move's nonces: {e}"),
        }
    }
    let writes: Vec<_> = moves.iter().map(move_write).collect::<Result<_, _>>()?;
    if let Err(e) = commit_outcome(&store, writes).await {
        // The record stored before signing stands, `pending` and able to
        // land: the next read settles it by its nonces.
        tracing::warn!(id = %moves[at].id, "storing a move's outcome: {e}");
    }
    // A payout this move's evidence settled (a "Move to Dash wallet" at a
    // held payout's inputs and nonces, P8).
    super::contact_payout::settled(session, wallet_id, &moves).await;
    session
        .hub
        .pump
        .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
    if let Some(leg) = contact {
        // Refused before any signature: the address goes back to the pair
        // (P5). Once one left, it is consumed.
        let give_back = released == 0;
        leg.outcome(&moves[at], give_back).await;
    }
    if cannot_land && let Err(e) = call {
        return Err(PlatformError::from(e).into());
    }
    let record = &moves[at];
    let settled = if record.cancel_of.is_some()
        && record.state != PlatformActivityState::Done
        && !record.can_land
    {
        moves.iter().position(|m| {
            m.state == PlatformActivityState::Done
                && m.cancel_of == record.cancel_of
                && m.terms() == record.terms()
        })
    } else {
        None
    };
    Ok((moves.swap_remove(settled.unwrap_or(at)), balance))
}

/// `to` as the script of one of the wallet's Core receiving addresses on
/// `network`, the only destination a withdrawal pays.
async fn own_core_destination(
    session: &NetworkSession,
    wallet_id: WalletId,
    network: Network,
    to: &str,
) -> Result<CoreScript, PlatformError> {
    let script = withdrawal::destination(network, to)?;
    // `destination` checked it parses, for this network.
    let address = std::str::FromStr::from_str(to.trim())
        .ok()
        .and_then(|a: dpp::dashcore::Address<_>| a.require_network(network).ok())
        .ok_or(PlatformError::InvalidArgument {
            detail: "not a Dash address of this network".into(),
        })?;
    let own = session
        .is_receiving_address(wallet_id, &address)
        .await
        .map_err(PlatformError::from)?;
    if !own {
        return Err(PlatformError::InvalidArgument {
            detail: "a move pays only one of this wallet's receiving addresses".into(),
        });
    }
    Ok(script)
}

/// `DashPay::platform_receive_address`: the lowest unused address of the
/// payment account (platform-wallet's `next_unused_receive_address`, from
/// public key material; the same one until a sync pass sees it funded).
pub(crate) async fn receive_address(
    net: &impl MoveNet,
    session: &NetworkSession,
    wallet: &PlatformWallet,
    network: Network,
) -> Result<PlatformReceiveAddress, PlatformError> {
    // It ships with the send: below address funds, nothing could spend it.
    address_sends_open_for(session, network)?;
    sends_active(net.sends_version().await)?;
    next_receive_address(session, wallet, network).await
}

/// The payment account's lowest unused address, as [`receive_address`]
/// names it, with no version check.
pub(crate) async fn next_receive_address(
    session: &NetworkSession,
    wallet: &PlatformWallet,
    network: Network,
) -> Result<PlatformReceiveAddress, PlatformError> {
    let (address, index) = next_receive(session, wallet).await?;
    Ok(PlatformReceiveAddress {
        address: bech32m(&address, network),
        index,
    })
}

/// [`next_receive_address`] with its index. Never the fallback of one of
/// the wallet's Shielded-funded registrations, and recorded as handed out
/// before it is returned, so no later fallback is it (C-funding F13;
/// [`retire_handed_out`]).
pub(crate) async fn next_receive(
    session: &NetworkSession,
    wallet: &PlatformWallet,
) -> Result<(PlatformAddress, u32), PlatformError> {
    let _issue = session.address_issue.lock().await;
    let handed_out = retire_handed_out(session, wallet).await?;
    // Marks the addresses with loaded credits used.
    pool(wallet).await?;
    let key = key_wallet::account::account_collection::PlatformPaymentAccountKey {
        account: ACCOUNT,
        key_class: 0,
    };
    let address = wallet
        .platform()
        .next_unused_receive_address(key)
        .await
        .map_err(PlatformError::from)?;
    let index = (pool(wallet).await?.get(&address))
        .and_then(|path| path.as_ref().last().copied())
        .map(u32::from)
        .ok_or_else(|| PlatformError::Internal {
            detail: "the receive address is not in the payment account".into(),
        })?;
    if handed_out.is_none_or(|h| index > h) {
        let scope = dw_appdb::local_scope(&WalletId(wallet.wallet_id()).to_string());
        (session.appdb_op(move |db| {
            db.raise_setting_durable(
                &scope,
                dw_appdb::DP_PLATFORM_RECEIVE_HANDED_OUT,
                u64::from(index),
            )
        }))
        .await
        .map_err(PlatformError::from)?;
    }
    Ok((address, index))
}

/// Restores, in the payment account, the marks of what the wallet handed
/// out, which the account keeps in memory only: every index below the
/// highest receive address handed out (that one stays Receive's until it
/// is funded) and every fallback the wallet's Shielded-funded registrations
/// were given ([`fallback_address`]) or a create published, and every
/// published tip address, each derived first if a reload has
/// not yet. Their durable record is the wallet's local scope of
/// `app.sqlite`, and the rows' own funding for a fallback given before it. One
/// of a restored row has no index on record, so it is searched for, within
/// [`SEARCH_WINDOW`](crate::restore::SEARCH_WINDOW) past what is derived.
/// Returns that highest index.
async fn retire_handed_out(
    session: &NetworkSession,
    wallet: &PlatformWallet,
) -> Result<Option<u32>, PlatformError> {
    use super::registration_rows::{Decoded, Funding};
    let id = WalletId(wallet.wallet_id()).to_string();
    let (rows, recorded, marked, handed_out, tips) = (session.appdb_op(move |db| {
        let scope = dw_appdb::local_scope(&id);
        let recorded =
            db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX)?;
        let handed_out = db.setting(&scope, dw_appdb::DP_PLATFORM_RECEIVE_HANDED_OUT)?;
        Ok((
            db.registration_rows(&id)?,
            recorded,
            db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX)?,
            handed_out,
            db.settings_with_prefix(&scope, "tip.platform/")?,
        ))
    }))
    .await
    .map_err(PlatformError::from)?;
    let index = |value: &str| {
        value.parse::<u32>().map_err(|_| PlatformError::Internal {
            detail: format!("an unreadable Platform address record {value:?}"),
        })
    };
    let handed_out = handed_out.as_deref().map(index).transpose()?;
    let named = (rows.iter()).filter_map(|row| match Funding::decode(&row.funding) {
        Decoded::Known(Funding::Shielded { fallback, .. }) => Some(fallback),
        _ => None,
    });
    let deepest = (recorded.iter().chain(tips.iter()))
        .map(|(_, value)| index(value))
        .collect::<Result<Vec<u32>, _>>()?
        .into_iter()
        .chain(handed_out)
        .max();
    let given = (recorded.into_iter()).filter_map(|(key, _)| {
        key.strip_prefix(dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX)
            .map(str::to_owned)
    });
    let published = tips
        .iter()
        .filter_map(|(key, _)| key.strip_prefix("tip.platform/").and_then(parse));
    let marked = (marked.into_iter()).filter_map(|(key, _)| {
        key.strip_prefix(dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX)
            .map(str::to_owned)
    });
    let own: BTreeSet<PlatformAddress> = (named.chain(marked)).filter_map(|a| parse(&a)).collect();
    let mut fallbacks: BTreeSet<PlatformAddress> = (given.filter_map(|a| parse(&a)))
        .chain(published)
        .chain(own.iter().copied())
        .collect();
    {
        let info = crate::wallet_read::info_of(wallet).await?;
        for identity in info
            .identity_manager
            .wallet_managed_identities(&wallet.wallet_id())
        {
            if let Some(bytes) = identity
                .dashpay()
                .profile
                .as_ref()
                .and_then(|p| p.platform_payment_address.as_deref())
                && let Some(address) = platform_wallet::profile_payment_address_to_string(
                    platform_wallet::ProfilePaymentAddressKind::Platform,
                    bytes,
                    session.vault.network(),
                )
                && let Some(address) = parse(&address)
            {
                fallbacks.insert(address);
            }
        }
    }
    if deepest.is_none() && fallbacks.is_empty() {
        return Ok(None);
    }
    with_payment_pool(wallet, |pool, source| {
        if let Some(deepest) = deepest {
            let next = pool.highest_generated().map_or(0, |h| h + 1);
            let missing = deepest.saturating_add(1).saturating_sub(next);
            (pool.generate_addresses(missing, source)).map_err(|e| PlatformError::Internal {
                detail: e.to_string(),
            })?;
        }
        derive_to(pool, source, &own)?;
        let given: Vec<u32> = (pool.addresses().iter())
            .filter(|(_, info)| {
                PlatformP2PKHAddress::from_address(&info.address)
                    .is_ok_and(|p| fallbacks.contains(&PlatformAddress::P2pkh(p.to_bytes())))
            })
            .map(|(index, _)| *index)
            .collect();
        for index in (0..handed_out.unwrap_or(0)).chain(given) {
            mark_index_used(pool, index)?;
        }
        Ok(())
    })
    .await?;
    Ok(handed_out)
}

/// Derives `pool` as far as the deepest of `addresses` within
/// [`SEARCH_WINDOW`](crate::restore::SEARCH_WINDOW) past what it holds. Nothing
/// when it holds them all, or none is found.
fn derive_to(
    pool: &mut key_wallet::managed_account::address_pool::AddressPool,
    source: &key_wallet::KeySource,
    addresses: &BTreeSet<PlatformAddress>,
) -> Result<(), PlatformError> {
    let index_of = |pool: &key_wallet::managed_account::address_pool::AddressPool, a: &_| {
        (pool.addresses().iter())
            .find(|(_, info)| {
                PlatformAddress::try_from(info.address.clone()).is_ok_and(|p| p == *a)
            })
            .map(|(index, _)| *index)
    };
    let missing: Vec<_> = (addresses.iter())
        .filter(|a| index_of(pool, a).is_none())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let error = |e: key_wallet::Error| PlatformError::Internal {
        detail: e.to_string(),
    };
    let next = pool.highest_generated().map_or(0, |h| h + 1);
    let mut ahead = pool.clone();
    ahead
        .generate_addresses(crate::restore::SEARCH_WINDOW, source)
        .map_err(error)?;
    let deepest = missing
        .into_iter()
        .filter_map(|a| index_of(&ahead, a))
        .max();
    if let Some(deepest) = deepest {
        pool.generate_addresses(deepest + 1 - next, source)
            .map_err(error)?;
    }
    Ok(())
}

/// Marks the derived address at `index` used; an index not derived is an
/// error, never skipped.
fn mark_index_used(
    pool: &mut key_wallet::managed_account::address_pool::AddressPool,
    index: u32,
) -> Result<(), PlatformError> {
    let address = (pool.address_at_index(index)).ok_or_else(|| PlatformError::Internal {
        detail: format!("the Platform payment address {index} is not derived"),
    })?;
    pool.mark_used(&address);
    Ok(())
}

/// `f` on the payment account's address pool and its public key source,
/// under one write lock of the wallet.
pub(super) async fn with_payment_pool<T>(
    wallet: &PlatformWallet,
    f: impl FnOnce(
        &mut key_wallet::managed_account::address_pool::AddressPool,
        &key_wallet::KeySource,
    ) -> Result<T, PlatformError>,
) -> Result<T, PlatformError> {
    use key_wallet::account::account_collection::PlatformPaymentAccountKey;
    let internal = |detail: &str| PlatformError::Internal {
        detail: detail.into(),
    };
    let mut wm = wallet.wallet_manager().write().await;
    let (core, info) = wm
        .get_wallet_mut_and_info_mut(&wallet.wallet_id())
        .ok_or(PlatformError::WalletNotFound)?;
    let key = PlatformPaymentAccountKey {
        account: ACCOUNT,
        key_class: 0,
    };
    let xpub = (core.accounts.platform_payment_accounts.get(&key))
        .map(|a| a.account_xpub)
        .ok_or_else(|| internal("the wallet has no Platform payment key"))?;
    let account = (info.core_wallet)
        .platform_payment_managed_account_at_index_mut(ACCOUNT)
        .ok_or_else(|| internal("the wallet has no Platform payment account"))?;
    f(&mut account.addresses, &key_wallet::KeySource::Public(xpub))
}

/// Whether `address` is one of the wallet's Platform payment addresses, at an
/// index the account holds or within [`SEARCH_WINDOW`] past it.
///
/// [`SEARCH_WINDOW`]: crate::restore::SEARCH_WINDOW
pub(super) async fn owns_platform_address(
    wallet: &PlatformWallet,
    address: &str,
) -> Result<bool, PlatformError> {
    let Some(address) = parse(address) else {
        return Ok(false);
    };
    let (pool, source) =
        with_payment_pool(wallet, |pool, source| Ok((pool.clone(), source.clone()))).await?;
    crate::receive::pool_owns(pool, source, move |a| {
        PlatformAddress::try_from(a.clone()).is_ok_and(|a| a == address)
    })
    .await
    .map_err(PlatformError::from)
}

pub(super) async fn platform_tip_address(
    session: &NetworkSession,
    wallet: &PlatformWallet,
    confirm: Option<&str>,
) -> Result<String, PlatformError> {
    if !session.platform.enabled() {
        return Err(PlatformError::FeatureOff {
            feature: "platform".into(),
        });
    }
    let network = session.vault.network();
    address_sends_open_for(session, network)?;
    let _issue = session.address_issue.lock().await;
    retire_handed_out(session, wallet).await?;
    let (address, index) = with_payment_pool(wallet, |pool, source| {
        let mut preview = pool.clone();
        let map = |e: key_wallet::Error| PlatformError::Internal {
            detail: e.to_string(),
        };
        let current = preview.next_unused(source).map_err(map)?;
        preview.mark_used(&current);
        let next = preview.next_unused(source).map_err(map)?;
        let index = preview
            .address_index(&next)
            .ok_or(PlatformError::Unavailable)?;
        let address = PlatformAddress::try_from(next).map_err(|e| PlatformError::Internal {
            detail: e.to_string(),
        })?;
        Ok((bech32m(&address, network), index))
    })
    .await?;
    if confirm == Some(&address) {
        let scope = dw_appdb::local_scope(&WalletId(wallet.wallet_id()).to_string());
        let key = format!("tip.platform/{address}");
        session
            .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&index.to_string())))
            .await?;
        retire_handed_out(session, wallet).await?;
    }
    Ok(address)
}

/// A new registration's fallback (C-funding F13), published beside the
/// identity it creates, so never an address handed out before: once the
/// account's marks of what was handed out are restored, under one lock of
/// the account its lowest unused address (the one Receive may be showing,
/// at or above the highest handed out) and the next are marked used, and
/// the next is the fallback. It is recorded durably, with its index,
/// before it is returned. A recorded one that never left this install
/// ([`unpublished_fallback`]) is given again instead, so registrations
/// dropped before their create was sent take no more of the account.
pub(crate) async fn fallback_address(
    session: &NetworkSession,
    wallet: &PlatformWallet,
    network: Network,
) -> Result<String, PlatformError> {
    let _issue = session.address_issue.lock().await;
    retire_handed_out(session, wallet).await?;
    if let Some(address) = unpublished_fallback(session, wallet).await? {
        return Ok(address);
    }
    let (fallback, index) = with_payment_pool(wallet, |pool, source| {
        let mut take = || -> Result<_, PlatformError> {
            let internal = |detail: String| PlatformError::Internal { detail };
            let next = (pool.next_unused(source)).map_err(|e| internal(e.to_string()))?;
            let index = (pool.address_index(&next))
                .ok_or_else(|| internal("the next Platform payment address has no index".into()))?;
            pool.mark_used(&next);
            Ok((next, index))
        };
        take()?;
        let (next, index) = take()?;
        let fallback = PlatformAddress::try_from(next).map_err(|e| PlatformError::Internal {
            detail: e.to_string(),
        })?;
        Ok((fallback, index))
    })
    .await?;
    let address = bech32m(&fallback, network);
    let scope = dw_appdb::local_scope(&WalletId(wallet.wallet_id()).to_string());
    let (key, value) = (
        dw_appdb::dp_registration_fallback(&address),
        index.to_string(),
    );
    (session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&value)))
        .await)
        .map_err(PlatformError::from)?;
    Ok(address)
}

/// The lowest recorded fallback that no registration row names and no
/// create published ([`dw_appdb::dp_registration_published`]): it never
/// left this install. `None` while any row is of a funding this build does
/// not read, as its fallback is unknown. A failed read, or a record that
/// does not read as an index, refuses the hand-out.
async fn unpublished_fallback(
    session: &NetworkSession,
    wallet: &PlatformWallet,
) -> Result<Option<String>, PlatformError> {
    use super::registration_rows::{Decoded, Funding};
    let id = WalletId(wallet.wallet_id()).to_string();
    let (rows, recorded, published) = (session.appdb_op(move |db| {
        let scope = dw_appdb::local_scope(&id);
        Ok((
            db.registration_rows(&id)?,
            db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX)?,
            db.settings_with_prefix(&scope, dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX)?,
        ))
    }))
    .await
    .map_err(PlatformError::from)?;
    let mut named = HashSet::new();
    for row in &rows {
        match Funding::decode(&row.funding) {
            Decoded::Known(Funding::Shielded { fallback, .. }) => {
                named.insert(fallback);
            }
            Decoded::Known(_) => {}
            Decoded::Unsupported => return Ok(None),
        }
    }
    let published: HashSet<&str> = (published.iter())
        .filter_map(|(key, _)| key.strip_prefix(dw_appdb::DP_REGISTRATION_PUBLISHED_PREFIX))
        .collect();
    let mut free = Vec::new();
    for (key, value) in &recorded {
        let Some(address) = key.strip_prefix(dw_appdb::DP_REGISTRATION_FALLBACK_PREFIX) else {
            continue;
        };
        let index = value.parse::<u32>().map_err(|_| PlatformError::Internal {
            detail: format!("an unreadable Platform address record {value:?}"),
        })?;
        if !named.contains(address) && !published.contains(address) {
            free.push((index, address.to_owned()));
        }
    }
    Ok(free.into_iter().min().map(|(_, address)| address))
}

/// The outcome's write; tests make it fail.
async fn commit_outcome(
    store: &Store,
    writes: Vec<(String, Option<String>)>,
) -> Result<(), PlatformError> {
    #[cfg(test)]
    if tests::outcome_write_fails(&store.appdb) {
        return Err(PlatformError::Storage {
            detail: "injected".into(),
        });
    }
    store.commit(writes).await
}

#[cfg(all(feature = "test-support", debug_assertions))]
impl NetworkSession {
    /// **Test only** (dw-app's tests of `authorize_platform_send`; no facade
    /// call): records a quoted send of `credits` for `wallet_id`, as
    /// `platform_send_quote` does but with no read, and returns its
    /// operation.
    #[doc(hidden)]
    pub fn quote_send_for_test(&self, wallet_id: WalletId, credits: u64) -> String {
        self.platform.send_ops.issue(SendOp {
            wallet: wallet_id,
            to: String::new(),
            amount: WithdrawAmount::Credits { credits },
            retry_of: None,
            credits,
            grant: None,
            plan: Plan {
                inputs: BTreeMap::new(),
                fee_source: PlatformAddress::P2pkh([0; 20]),
                fee: 0,
                reserve: 0,
                fee_from_output: true,
            },
        })
    }

    /// **Test only**: forgets the quoted send `operation`, as its send or
    /// an eviction does.
    #[doc(hidden)]
    pub fn forget_send_for_test(&self, operation: &str) {
        self.platform
            .send_ops
            .ops()
            .retain(|(id, _)| id != operation);
    }
}

#[cfg(all(feature = "test-fund", debug_assertions))]
impl NetworkSession {
    /// **Test only** (dwcli `platform-addr fund`, the release-0.1 testnet
    /// smoke; the app never calls it, and it is no facade call): funds the
    /// wallet's first Platform payment address from its Core balance with
    /// an asset lock of `duffs`. `address_grant` is a `PlatformOp` grant
    /// with credits (the address's signer), `spend_grant` a `Spend` grant
    /// (the asset lock's inputs and credit key, which no Platform scope
    /// reaches). No lease, no fence: a lock broadcast and not consumed is
    /// left to the library's tracked asset locks.
    #[doc(hidden)]
    pub async fn fund_platform_addresses_for_test(
        self: &Arc<Self>,
        wallet_id: WalletId,
        duffs: u64,
        address_grant: String,
        spend_grant: String,
    ) -> Result<PlatformAddressBalance, CreditsError> {
        self.refuse_platform_funds(wallet_id)?;
        self.dashpay(wallet_id)
            .on_wallet(move |session, manager, wallet| async move {
                // The input bound (`lock_inputs`), before a grant is redeemed.
                super::lock_inputs::check(&wallet, duffs).await?;
                let vault = session.vault.clone();
                let w = wallet_id.0;
                let (address_signer, lock_signer) = tokio::task::spawn_blocking(move || {
                    let token = vault.redeem_grant(
                        &address_grant,
                        dw_vault::GrantKind::PlatformOp,
                        Some(&w),
                    )?;
                    let address = vault.platform_signer(
                        &w,
                        &token,
                        dw_vault::SignerScope::PlatformAddress,
                    )?;
                    let token =
                        vault.redeem_grant(&spend_grant, dw_vault::GrantKind::Spend, Some(&w))?;
                    let lock = super::lock_inputs::Capped::new(vault.signer(&w, &token)?);
                    Ok::<_, dw_vault::VaultError>((address, lock))
                })
                .await
                .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
                .map_err(PlatformError::from)?;
                let (hash, path) = {
                    let wm = wallet.wallet_manager().read().await;
                    let info = (wm.get_wallet_info(&wallet.wallet_id()))
                        .ok_or(PlatformError::WalletNotFound)?;
                    let account = (info.core_wallet)
                        .platform_payment_managed_account_at_index(ACCOUNT)
                        .ok_or(PlatformError::Unavailable)?;
                    let first = (account.addresses.addresses().values().next())
                        .ok_or(PlatformError::Unavailable)?;
                    let p2pkh =
                        PlatformP2PKHAddress::from_address(&first.address).map_err(|e| {
                            PlatformError::Internal {
                                detail: e.to_string(),
                            }
                        })?;
                    (p2pkh.to_bytes(), first.path.clone())
                };
                let signer = super::signers::VaultPlatformAddressSigner::new(
                    address_signer,
                    [(hash, path)].into(),
                    Arc::new(super::lease::SignatureCount::default()),
                )
                .map_err(PlatformError::from)?;
                let funded = wallet
                    .platform()
                    .fund_from_asset_lock(
                        platform_wallet::AssetLockFunding::FromWalletBalance {
                            amount_duffs: duffs,
                            account_index: 0,
                        },
                        ACCOUNT,
                        [(PlatformAddress::P2pkh(hash), None)].into(),
                        Vec::new(),
                        &signer,
                        &lock_signer,
                        None,
                        None,
                    )
                    .await;
                match funded {
                    Ok(_) => {}
                    Err(_) if lock_signer.refused() => {
                        return Err(lock_signer.refusal().into());
                    }
                    Err(e) => return Err(PlatformError::from(e).into()),
                }
                session
                    .hub
                    .pump
                    .mark_platform(wallet_id, [PlatformChange::PlatformAddresses]);
                Ok(balance(&session, &manager, &wallet, session.vault.network()).await)
            })
            .await
    }
}

#[path = "platform_register.rs"]
mod register;
pub(crate) use register::{
    PlanFund, PlanWrite, PlanWriter, RegisterAsk, RegisterOutcome, register_fund, register_held,
};

#[cfg(test)]
#[path = "platform_moves_tests.rs"]
pub(crate) mod tests;
