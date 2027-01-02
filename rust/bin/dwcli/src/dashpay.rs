//! E0-09 DashPay commands: `dashpay`, `identity`, `name`, `contact`,
//! `pay-contact`, `profile` and `invite`, and 0.1's `shielded`. They call the facade only
//! (`NetworkSession::dashpay`, `docs/contracts/m4-dashpay-engine.md`), never
//! platform-wallet, so the T2/T3 suites drive DashPay the way a UI host does.
//!
//! Every command prints one JSON line on stdout: `{"ok":true,"result":…}`
//! with the facade's record in its serde form, or
//! `{"ok":false,"error":{"code":…,"message":…,"params":{…}}}` with exit
//! status 1. `code` is the stable code (m4 §4, or m1's for vault and engine
//! calls); `params` holds the code's parameters, such as `call` of
//! `platform.not_implemented`. Calls still stubbed report that code and fill
//! in as the DP tasks land.
//!
//! Writes ask for their grant the way a host does: a `PlatformOp` capped by
//! the quote's or `grant_request`'s `GrantRequest`, from `Vault.authorize`;
//! the request is printed with the result. The calls the contract gives no
//! quote (`identity resume`, `finish-asset-locks`, `faucet-key`) take their
//! caps as `--max-duffs` and `--max-credits`.
//!
//! Bearer inputs (invitation links, scanned payloads that may carry a
//! `dapk`) are read from stdin or `--input-file`, never from argv (m4 §1).
//!
//! State the engine keeps per session (scan ids, avatar candidates, leases,
//! a running registration, the dispatch tombstones `resolve-lock` reads)
//! dies with a one-shot process. `dashpay session` keeps one engine open
//! and runs one command per stdin line: `{"args":[…],"input":…,"id":…}`
//! in, the command's JSON line (with `id`) out. A request line is read and
//! parsed into zeroizing buffers only (`request.rs`), and its `args` are
//! checked against the command grammar (`grammar.rs`) before clap copies
//! them. A panic, in dwcli or in an engine task, answers its request with
//! `internal` (outcome unknown) and the session goes on, unless the health
//! probe then fails, which ends it with `session_poisoned`.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use dw_engine::platform::{
    ActivityFilter, AvatarChange, AvatarError, AvatarSize, AvatarSource, BearerSecret,
    ContactError, ContactQuery, ContactSection, ContactSort, CreditsError, DashPay, FlowKind,
    GrantAction, GrantRequest, IdentityError, InitialProfile, InvitationError, LockKindId, MoveFor,
    MovePurpose, MoveToCoreQuote, NameError, PlatformError, PlatformPayment, PrivateDetails,
    ProfileBaseline, ProfileEdit, ProfileError, RegistrationError, RegistrationFunding,
    RegistrationRequest, RegistrationWait, ReviewedMove, ScannedCode, ShieldedError,
    ShieldedMoveTo, ShieldedSpendKind, ShieldedStatus, WithdrawAmount, WithdrawOutcome,
    WithdrawQuote, check_username,
};
use dw_engine::{
    ContactRecipient, Engine, EngineError, NetworkSession, PreparedSummary, PreparedTx,
    SendFailure, TASK_PANICKED,
};
use dw_vault::{GrantPurpose, VaultError};
use serde::Serialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::pay::{credential, wallet_id};

mod grammar;
mod request;

pub(crate) use request::ZeroStdin;

#[derive(Subcommand)]
pub enum DashPayCommand {
    /// DashPay status, sync, notifications and the flow journal.
    Dashpay {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: StatusCmd,
    },
    /// The wallet's identities: list, registration, credits.
    Identity {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: IdentityCmd,
    },
    /// Usernames (DPNS).
    Name {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: NameCmd,
    },
    /// Contacts, contact requests and payment locks.
    Contact {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: ContactCmd,
    },
    /// Pay a contact (DP3-01): a `TxDraft` whose recipient is the
    /// contact, prepared under a `Payment` grant of the amount and fee, and
    /// broadcast. `--accept`: "Accept and pay" a pending request, both
    /// under one credential and one `AcceptAndPay` lease.
    PayContact {
        #[command(flatten)]
        common: Common,
        #[command(flatten)]
        who: Who,
        contact: String,
        /// Duffs.
        #[arg(long)]
        amount: u64,
        #[arg(long)]
        subtract_fee: bool,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        accept: bool,
        /// Prepare the payment, then abandon it unsent: the confirm
        /// sheet's Cancel.
        #[arg(long, conflicts_with = "accept")]
        cancel: bool,
    },
    /// The DashPay profile.
    Profile {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Invitation links.
    Invite {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: InviteCmd,
    },
    /// Platform addresses (release 0.1): the balance, its activity and
    /// "Move to Dash wallet".
    PlatformAddr {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: PlatformAddrCmd,
    },
    /// Shielded funds (0.1): the wallet's account in Platform's shielded
    /// pool. Core amounts in duffs, pool amounts in credits.
    Shielded {
        #[command(flatten)]
        common: Common,
        #[command(subcommand)]
        cmd: ShieldedCmd,
    },
}

/// An unfinished transfer's kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum TransferKind {
    Shielded,
    PlatformAddress,
}

impl From<TransferKind> for LockKindId {
    fn from(k: TransferKind) -> Self {
        match k {
            TransferKind::Shielded => LockKindId::Shielded,
            TransferKind::PlatformAddress => LockKindId::PlatformAddress,
        }
    }
}

#[derive(Subcommand)]
pub enum ShieldedCmd {
    /// The account status, including the reason a local hold stopped the last sync.
    Status,
    /// Run a sync pass now and show the status, or report a local hold.
    Sync,
    /// The fundraising address (diversifier index 1) and how many notes
    /// the Shielded balance has received, spent ones and change included.
    /// A fresh process has scanned nothing, so it runs a sync pass first
    /// when the count is not known yet (`null` if that pass did not
    /// complete; a failed sync fails the command, `shielded.sync_failed`
    /// when the pass reports a failure). The incoming viewing key, which
    /// shows every payment the balance receives, only with
    /// `--reveal-viewing-key` (a `revealSecret` grant).
    Fundraising {
        #[arg(long)]
        reveal_viewing_key: bool,
    },
    /// The shielded receive address, or with `--new` another of the same
    /// account, new on every call.
    Address {
        #[arg(long)]
        new: bool,
    },
    /// Core -> Shielded: an asset lock of `--duffs` from the Core balance
    /// into the pool.
    Shield {
        #[arg(long)]
        duffs: u64,
        /// Print the quote only.
        #[arg(long)]
        quote_only: bool,
    },
    /// Apply a pending Core -> Shielded lock, or check one of unknown
    /// consumption again (the same lock; only a proved apply settles it).
    ShieldResume { txid: String },
    /// Shielded -> Shielded: send `--credits` to a shielded address.
    Send {
        #[arg(long)]
        to: String,
        #[arg(long)]
        credits: u64,
        /// At most 32 bytes.
        #[arg(long)]
        memo: Option<String>,
        #[arg(long)]
        quote_only: bool,
        /// Send even though a payment from before a restart may still go
        /// through (`shielded.unrecorded_spend`).
        #[arg(long)]
        confirm_unrecorded: bool,
    },
    /// Shielded -> Core: withdraw `--credits` to a Core address, or to a
    /// fresh receive address of the wallet.
    Unshield {
        #[arg(long)]
        credits: u64,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        quote_only: bool,
        /// Withdraw even though a payment from before a restart may still
        /// go through (`shielded.unrecorded_spend`).
        #[arg(long)]
        confirm_unrecorded: bool,
    },
    /// Shielded -> Platform: unshield `--credits` to one of the wallet's
    /// own Platform addresses, or to its Platform receive address.
    UnshieldToPlatform {
        #[arg(long)]
        credits: u64,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        quote_only: bool,
        /// Unshield even though a payment from before a restart may still
        /// go through (`shielded.unrecorded_spend`).
        #[arg(long)]
        confirm_unrecorded: bool,
    },
    /// Shielded -> the wallet's own Dash wallet (`core`) or Platform address
    /// (`platform`): `--credits`, or the most it can move (`--max`), in as
    /// many transitions as the notes take.
    Move {
        #[arg(long, value_parser = ["core", "platform"])]
        to: String,
        #[arg(long, conflicts_with = "max")]
        credits: Option<u64>,
        #[arg(long)]
        max: bool,
        #[arg(long)]
        quote_only: bool,
        #[arg(long)]
        confirm_unrecorded: bool,
        /// Lock the vault first, so the passphrase authorises this move
        /// alone and its lease holds its own key, as a payment authorised
        /// on a locked vault does.
        #[arg(long)]
        locked: bool,
    },
    /// The shielded history, pending rows first, then newest first.
    History {
        #[arg(long, default_value_t = 0)]
        offset: u32,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
}

#[derive(Args)]
pub struct Common {
    /// Wallet id; the oldest wallet when omitted.
    #[arg(long, global = true)]
    wallet: Option<String>,
    /// Start SPV, and with it the DashPay bring-up, before the command, and
    /// stop it after. A command that reads Platform needs it: proofs verify
    /// only with quorum keys SPV verified (`platform.context_unavailable`
    /// without it).
    #[arg(long, global = true)]
    spv: bool,
}

#[derive(Args)]
pub struct Who {
    /// The wallet's identity (Base58); the main identity when omitted.
    #[arg(long)]
    identity: Option<String>,
}

impl Who {
    /// `--identity`, or the main identity.
    fn or_main(self, dp: &DashPay) -> Result<String, CliError> {
        if let Some(id) = self.identity {
            return Ok(id);
        }
        dp.identities()?
            .into_iter()
            .find(|i| i.is_main)
            .map(|i| i.identity)
            .ok_or_else(|| PlatformError::Identity(IdentityError::NotFound).into())
    }
}

/// The caps of a `PlatformOp` grant for a call with no quote (0: that part
/// is not granted).
#[derive(Args)]
pub struct Caps {
    #[arg(long, default_value_t = 0)]
    max_duffs: u64,
    #[arg(long, default_value_t = 0)]
    max_credits: u64,
}

impl From<Caps> for GrantRequest {
    fn from(c: Caps) -> Self {
        GrantRequest {
            max_duffs: c.max_duffs,
            max_credits: c.max_credits,
        }
    }
}

/// Where a bearer input comes from: stdin, or this file.
#[derive(Args)]
pub struct SecretInput {
    #[arg(long)]
    input_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum StatusCmd {
    /// Run DashPay commands from stdin in one engine session, one JSON
    /// request per line: `{"args":["contact","scan"],"input":"…","id":1}`.
    /// `input` is the command's bearer input; `id` is echoed. Each answer
    /// is that command's JSON line plus `id` (none for a line that is not
    /// a JSON object), in order; the last line is `{"requests":N}`. With
    /// `--spv`, a failed SPV start answers nothing but that error.
    Session,
    /// The banner state (`DashPayStatus`).
    Status,
    /// Run one DashPay pass now and report it.
    Sync,
    /// Tools ▸ Information's DashPay card (`DashPaySyncStatus`).
    SyncStatus,
    /// The wallet's live flow leases.
    Leases,
    /// What the engine knows about a handed-off artifact: a txid, a
    /// state-transition hash or a funding step id.
    DispatchStatus { artifact: String },
    /// Notifications: pending, new and earlier events.
    Events {
        #[command(flatten)]
        who: Who,
        /// An event id.
        #[arg(long)]
        cursor: Option<u64>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// The unread notification count.
    Unread {
        #[command(flatten)]
        who: Who,
    },
    /// Mark events up to this id read.
    MarkRead {
        #[command(flatten)]
        who: Who,
        up_to: u64,
    },
}

#[derive(Subcommand)]
pub enum IdentityCmd {
    /// The wallet's identities.
    List,
    /// One identity with its revision and public keys.
    Show {
        #[command(flatten)]
        who: Who,
    },
    /// Make an identity the main one.
    SetMain { identity: String },
    /// Fetch an identity's credit balance (`null`: not on Platform yet).
    Balance {
        #[command(flatten)]
        who: Who,
    },
    /// Discover the identities of this wallet's seed.
    Discover,
    /// Fetch an identity's keys and revision from Platform, then its
    /// balance; every identity of the wallet with `--all`.
    Refresh {
        #[command(flatten)]
        who: Who,
        #[arg(long, conflicts_with = "identity")]
        all: bool,
    },
    /// Look an identity up on Platform by id or DPNS name; adds nothing to
    /// the wallet (`null`: none).
    Find { query: String },
    /// Register an identity with a username: quote, authorize, start.
    /// Funded from the Core balance unless a funding option is given.
    Register {
        #[command(flatten)]
        reg: RegistrationArgs,
        /// Fund with a stashed invitation (`invite stash` id).
        #[arg(long, group = "funding")]
        invitation_id: Option<String>,
        /// Register the name for an identity that already exists.
        #[arg(long, group = "funding")]
        existing_identity: Option<String>,
        /// Fund with a faucet asset lock: the `identity faucet-key` id
        /// (developer builds).
        #[arg(long, group = "funding", requires = "faucet_proof_file")]
        faucet_key: Option<String>,
        /// File holding the faucet's `assetLockProof` (hex).
        #[arg(long, requires = "faucet_key")]
        faucet_proof_file: Option<PathBuf>,
        /// Fund from the Shielded balance, at the denomination its quote
        /// names.
        #[arg(long, group = "funding")]
        from_shielded: bool,
    },
    /// The registration rows and what each waits for.
    Registrations,
    /// Advance a parked registration (authorizes with the caps when it
    /// waits for an unlock or a confirmation).
    Resume {
        draft: String,
        #[command(flatten)]
        caps: Caps,
    },
    /// Discard a registration whose funds were never committed.
    Discard { draft: String },
    /// Tools ▸ Repair "Finish transfers": resume stranded asset locks.
    FinishAssetLocks {
        #[command(flatten)]
        caps: Caps,
    },
    /// The wallet's unfinished transfers: Core -> Shielded locks whose
    /// Platform side is not known to have happened, its own and restored.
    UnfinishedTransfers,
    /// Finish one unfinished transfer on the same lock (only a proved
    /// apply finishes it).
    FinishTransfer {
        txid: String,
        #[arg(long, default_value_t = 0)]
        vout: u32,
        #[arg(long, value_enum, default_value_t = TransferKind::Shielded)]
        kind: TransferKind,
    },
    /// Derive an asset-lock key for the faucet (developer builds).
    FaucetKey {
        #[command(flatten)]
        caps: Caps,
    },
    /// Top up an identity's credits from the Core balance.
    TopUp {
        #[command(flatten)]
        who: Who,
        #[arg(long)]
        duffs: u64,
        /// Print the quote only.
        #[arg(long)]
        quote_only: bool,
    },
    /// Top up an identity's credits from the wallet's Platform addresses.
    TopUpFromPlatform {
        #[command(flatten)]
        who: Who,
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        credits: Option<u64>,
        /// The usable balance less what the first input keeps for the fee.
        #[arg(long)]
        all: bool,
        /// Print the quote only.
        #[arg(long)]
        quote_only: bool,
    },
    /// Top-up asset locks Platform has not taken yet.
    TopUpPending,
    /// Top-up fundings whose outcome is unknown (Tools ▸ Repair resolves
    /// them).
    TopUpStuck,
    /// Apply a pending top-up lock (`identity top-up-pending`).
    TopUpResume { txid: String },
    /// Resolve a pending top-up lock whose consumption is unknown (its
    /// credits arrived): it no longer blocks the identity's top-ups.
    TopUpResolve { txid: String },
    /// Withdraw credits to a Core address. Before one is signed, each start ends with
    /// what came of an earlier withdrawal whose result wasn't known, until a later one is
    /// stored. So does one that went through whose answer could not be written. Where
    /// there is no quote, the identity's balance and `identity withdrawals` say it. Within
    /// one `dashpay session` it is told once, and asked again the withdrawal goes on:
    /// after `credits.withdrawal_landed`, `credits.earlier_withdrawal_unknown` or
    /// `credits.earlier_unknown` a script must not just repeat the request, which then is
    /// a second withdrawal.
    Withdraw {
        #[command(flatten)]
        who: Who,
        #[arg(long, required_unless_present = "quote_only")]
        to: Option<String>,
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        credits: Option<u64>,
        /// Everything but the fee reserve.
        #[arg(long)]
        all: bool,
        /// Print the quote only.
        #[arg(long)]
        quote_only: bool,
    },
    /// The identity's recent withdrawals on Platform, newest first.
    Withdrawals {
        #[command(flatten)]
        who: Who,
    },
    /// Credit costs and thresholds.
    Costs,
}

/// What `identity register` and `invite claim` share.
#[derive(Args)]
pub struct RegistrationArgs {
    #[arg(long)]
    label: String,
    /// The name used while a contested `label` is decided.
    #[arg(long)]
    temporary_label: Option<String>,
    #[arg(long)]
    display_name: Option<String>,
    #[arg(long)]
    public_message: Option<String>,
    /// Avatar for the initial profile, prepared from this URL.
    #[arg(long)]
    avatar_url: Option<String>,
    /// Print the quote only.
    #[arg(long)]
    quote_only: bool,
    /// Start past this earlier registration's unknown funding (repeatable;
    /// the draft or funding step `registration.in_progress` names), once
    /// the user confirmed that its payment may still confirm, as a lock to
    /// recover later (DEC-197, DEC-198).
    #[arg(long)]
    past_unknown_funding: Vec<String>,
}

#[derive(Subcommand)]
pub enum NameCmd {
    /// The offline rule checklist (needs no wallet).
    Check { label: String },
    /// Whether a label is available, taken or contested.
    Availability { label: String },
    /// Register an extra name for an identity.
    Register {
        #[command(flatten)]
        who: Who,
        label: String,
    },
    /// The identity's own contest for `label`.
    Contest {
        #[command(flatten)]
        who: Who,
        label: String,
    },
    /// DPNS prefix search.
    Search {
        prefix: String,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Exact lookup (`null` if no such name).
    Resolve { username: String },
}

#[derive(Subcommand)]
pub enum ContactCmd {
    /// Contacts by section (requests, contacts, pending, hidden).
    List {
        #[command(flatten)]
        who: Who,
        /// requests | contacts | pending | hidden; repeatable, all when
        /// omitted.
        #[arg(long = "section", value_parser = snake::<ContactSection>)]
        sections: Vec<ContactSection>,
        /// display_name | username | date_added | last_activity
        #[arg(long, default_value = "display_name", value_parser = snake::<ContactSort>)]
        sort: ContactSort,
        #[arg(long)]
        text: Option<String>,
    },
    /// One contact (`null` if unknown).
    Show {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    /// Contacts waiting for an unlock to finish their crypto.
    PendingSetup,
    /// Whether a contact request to `contact` is possible.
    Eligibility {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    /// Send a contact request to `contact`, or with `--scanned` to the
    /// scanned payload read from stdin (`dash:?du=&dapk=` or a user link).
    Request {
        #[command(flatten)]
        who: Who,
        #[arg(required_unless_present = "scanned", conflicts_with = "scanned")]
        contact: Option<String>,
        #[arg(long)]
        scanned: bool,
        #[command(flatten)]
        input: SecretInput,
    },
    /// Verify a scanned payload read from stdin.
    Scan {
        #[command(flatten)]
        input: SecretInput,
    },
    /// Accept a contact request (send the reverse request).
    Accept {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    Ignore {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    Unignore {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    /// Set the private details (alias, note, hidden); the whole set, so an
    /// omitted option is cleared.
    Details {
        #[command(flatten)]
        who: Who,
        contact: String,
        #[arg(long)]
        alias: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        hidden: bool,
        /// Authorize publishing them as encrypted `contactInfo`.
        #[arg(long)]
        publish: bool,
    },
    /// Add the DashPay keys 4–5 to an identity that lacks them.
    EnableKeys {
        #[command(flatten)]
        who: Who,
    },
    /// The identity's `dashpay://user` link.
    Link {
        #[command(flatten)]
        who: Who,
    },
    /// The payment lock an ambiguous broadcast set (`null` if none).
    Lock {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    /// Reconcile a payment lock with the dispatch evidence.
    ResolveLock {
        #[command(flatten)]
        who: Who,
        contact: String,
    },
    /// Payments to and from a contact, newest first.
    Activity {
        #[command(flatten)]
        who: Who,
        contact: String,
        /// all | sent | received
        #[arg(long, default_value = "all", value_parser = snake::<ActivityFilter>)]
        filter: ActivityFilter,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// The Pay screen's frequent contacts.
    Frequent {
        #[command(flatten)]
        who: Who,
        #[arg(long, default_value_t = 8)]
        limit: u32,
    },
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// An identity's profile, own or another user's (`null` if none).
    #[command(visible_alias = "get")]
    Show {
        #[command(flatten)]
        who: Who,
    },
    /// Display name and public message limits.
    Limits,
    /// Whether avatar uploads (Imgur) are configured.
    UploadAvailable,
    /// Publish the whole profile: an omitted `--display-name` or
    /// `--public-message` is cleared, and the avatar is kept unless an
    /// avatar option is given. The edit is made against the profile `show`
    /// shows now (or `--baseline`): one changed on Platform since is
    /// `profile.conflict`, with Platform's.
    Set {
        #[command(flatten)]
        who: Who,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        public_message: Option<String>,
        #[arg(long, group = "avatar")]
        avatar_url: Option<String>,
        /// An image file, uploaded when the engine needs a URL for it.
        #[arg(long, group = "avatar")]
        avatar_file: Option<PathBuf>,
        #[arg(long, group = "avatar")]
        remove_avatar: bool,
        /// The profile the edit is made against, as `show` printed it
        /// (JSON; `null`: none).
        #[arg(long, conflicts_with = "force")]
        baseline: Option<String>,
        /// Replace whatever profile Platform holds.
        #[arg(long)]
        force: bool,
    },
    /// Turn a picture into an avatar candidate (DP4-02): a URL or a
    /// Gravatar address is fetched now, a file decoded; prints the
    /// candidate with its preview.
    #[command(group(clap::ArgGroup::new("source").required(true)))]
    PrepareAvatar {
        #[arg(long, group = "source")]
        url: Option<String>,
        #[arg(long, group = "source")]
        file: Option<PathBuf>,
        /// The e-mail address whose Gravatar to use.
        #[arg(long, group = "source")]
        gravatar: Option<String>,
    },
    /// "Load contact pictures" for this network: prints it, or sets it
    /// with `--set on|off`.
    Pictures {
        #[arg(long, value_parser = ["on", "off"])]
        set: Option<String>,
    },
    /// Any identity's avatar thumbnail (PNG, base64; `null` if none).
    Avatar {
        identity: String,
        /// small | large
        #[arg(long, default_value = "small", value_parser = snake::<AvatarSize>)]
        size: AvatarSize,
    },
}

#[derive(Subcommand)]
pub enum PlatformAddrCmd {
    /// The balance and the funded addresses, as the last sync pass left
    /// them.
    Status,
    /// The activity rows, newest first (a pending move settled first).
    Activity,
    /// Money on its way between the wallet's own balances, oldest first.
    Incoming,
    /// Run a sync pass now and print the balance after it.
    Sync,
    /// "Move to Dash wallet": withdraw to the wallet's own Core receiving
    /// address.
    MoveToCore {
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        credits: Option<u64>,
        /// Every input at or above the input minimum, less the fee, at
        /// most Platform's largest withdrawal.
        #[arg(long)]
        all: bool,
        /// Print the quote only.
        #[arg(long)]
        quote_only: bool,
    },
    /// Test only (the release-0.1 smoke; debug builds with the
    /// `platform-addr-fund` feature): fund the first Platform address from
    /// the Core balance with an asset lock of `duffs`.
    #[cfg(feature = "platform-addr-fund")]
    Fund {
        #[arg(long)]
        duffs: u64,
    },
}

/// What `platform-addr fund`'s Spend grant allows above the lock: the
/// asset lock transaction's fee.
#[cfg(feature = "platform-addr-fund")]
const FUND_FEE_ALLOWANCE: u64 = 100_000;

#[derive(Subcommand)]
pub enum InviteCmd {
    /// Claim an invitation read from stdin: stash it, quote, authorize and
    /// start the registration it funds. The link stays stashed (also with
    /// `--quote-only`, and on errors, which carry its `link_id`); `invite
    /// forget` drops it.
    Claim {
        #[command(flatten)]
        reg: RegistrationArgs,
        #[command(flatten)]
        input: SecretInput,
    },
    /// Stash an invitation link read from stdin; prints its id.
    Stash {
        #[command(flatten)]
        input: SecretInput,
    },
    /// A stashed link's status.
    Status { link_id: String },
    /// The stashed links, oldest first.
    Pending,
    /// Delete a stashed link.
    Forget { link_id: String },
    /// Test-only (DP5-02 T2): fund an invitation of `--duffs` from the
    /// wallet and write its link to `--out` (0600, never printed). The
    /// voucher key is derived from the wallet's phrase in `--phrase-file`.
    #[cfg(feature = "invitation-create-test")]
    Create {
        #[arg(long)]
        duffs: u64,
        /// The inviter's username, the link's `du`.
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        phrase_file: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

/// Parses a facade enum from its serde (snake-case) name, so the CLI and
/// the JSON spell values alike.
fn snake<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, String> {
    serde_json::from_value(Value::String(s.to_string())).map_err(|e| e.to_string())
}

/// A failed command: a stable code, diagnostic text and the code's
/// parameters.
#[derive(Debug)]
pub(crate) struct CliError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) params: Value,
    /// A panic (dwcli's, or an engine task's) caused it: the outcome is
    /// unknown, and a session checks the engine's health.
    panicked: bool,
}

impl CliError {
    fn new(code: &'static str, message: impl ToString, params: Value) -> Self {
        Self {
            code,
            message: message.to_string(),
            params,
            panicked: false,
        }
    }

    /// Whether this is a facade's `internal` error for a panicking engine
    /// task: its `detail` is [`TASK_PANICKED`], or ends with it (the
    /// engine error's `Display`).
    fn is_task_panic(&self) -> bool {
        self.code.ends_with("internal")
            && self
                .params
                .get("detail")
                .and_then(Value::as_str)
                .is_some_and(|d| d.ends_with(TASK_PANICKED))
    }

    /// `invalid_argument` and `internal` carry `detail`, as the facade's
    /// do.
    fn invalid(message: impl ToString) -> Self {
        Self::detail("invalid_argument", message.to_string())
    }

    fn is_panic(&self) -> bool {
        self.panicked
    }

    fn detail(code: &'static str, detail: String) -> Self {
        Self::new(code, &detail, json!({"detail": detail}))
    }
}

fn platform_params(e: &PlatformError) -> Value {
    use PlatformError as P;
    match e {
        P::Unavailable
        | P::Timeout
        | P::ProofInvalid
        | P::TrustMismatch
        | P::ContextUnavailable
        | P::SignerUnavailable
        | P::SeedMismatch
        | P::GrantInvalid
        | P::Cancelled
        | P::Restored
        | P::LeaseExpired
        | P::NetworkNotOpen
        | P::WalletNotFound
        | P::GapLimit
        | P::RescanInterrupted
        | P::NotForSale
        | P::Identity(IdentityError::NotFound)
        | P::Profile(ProfileError::Empty | ProfileError::UnsupportedContract) => json!({}),
        P::InsufficientCredits { needed, available } => {
            json!({"needed": needed, "available": available})
        }
        P::GrantExceeded {
            purpose,
            needed,
            remaining,
        } => json!({"purpose": purpose, "needed": needed, "remaining": remaining}),
        P::BroadcastUnknown { artifact } | P::WillBeSent { artifact } => {
            json!({"artifact": artifact})
        }
        P::NeedsGrant { purpose } => json!({"purpose": purpose}),
        P::Identity(IdentityError::KeysMissing { purpose }) => json!({"purpose": purpose}),
        P::Profile(ProfileError::TooLong { field, length, max }) => {
            json!({"field": field, "length": length, "max": max})
        }
        P::Profile(ProfileError::Conflict { current }) => json!({"current": current}),
        P::LeaseRevoked { cause } => json!({"cause": cause}),
        P::FeatureOff { feature } => json!({"feature": feature}),
        P::SyncNotReady { state } => json!({"state": state.as_str()}),
        P::SessionOff => json!({"feature": "platform"}),
        P::NotImplemented { call } => json!({"call": call}),
        P::PriceChanged { expected, listed } => json!({"expected": expected, "listed": listed}),
        P::InvalidArgument { detail } | P::Storage { detail } | P::Internal { detail } => {
            json!({"detail": detail})
        }
    }
}

fn name_params(e: &NameError) -> Value {
    match e {
        NameError::Invalid { rules } => json!({"rules": rules}),
        NameError::Taken
        | NameError::ContestOpen
        | NameError::Locked
        | NameError::UnavailableForInvite => json!({}),
        NameError::Platform(p) => platform_params(p),
    }
}

fn invitation_params(e: &InvitationError) -> Value {
    match e {
        InvitationError::Invalid
        | InvitationError::Claimed
        | InvitationError::Expired
        | InvitationError::AlreadyHasIdentity => json!({}),
        InvitationError::Platform(p) => platform_params(p),
    }
}

fn registration_params(e: &RegistrationError) -> Value {
    use RegistrationError as R;
    match e {
        R::IslockTimeout
        | R::AlreadyHasUsername
        | R::IdentityFound
        | R::IdentityOutOfReach
        | R::IdentityUnchecked
        | R::Unsupported
        | R::FundedElsewhere
        | R::FundingCancelled
        | R::NotSynced
        | R::CoinsLocked
        | R::CoinsChanged
        | R::QuoteChanged
        | R::Refunded
        | R::PaymentConsumed
        | R::RegisteredElsewhere => json!({}),
        R::ShieldedNotReady { reason, ready_at } => {
            json!({"reason": reason, "ready_at": ready_at})
        }
        R::FundingUnknownRecent { draft, wait_secs } => {
            json!({"draft": draft, "wait_secs": wait_secs})
        }
        R::InProgress { draft } => json!({"draft": draft}),
        R::FundingInsufficient {
            needed,
            available,
            held,
            held_reason,
        } => {
            json!({"needed": needed, "available": available, "held": held, "held_reason": held_reason.map(|r| r.as_str())})
        }
        R::Recoverable { draft } => json!({"draft": draft}),
        R::Name(n) => name_params(n),
        R::Invitation(i) => invitation_params(i),
        R::Credits(c) => credits_params(c),
        R::Platform(p) => platform_params(p),
    }
}

fn contact_params(e: &ContactError) -> Value {
    use ContactError as C;
    match e {
        C::Ineligible { reason } => json!({"reason": reason}),
        C::PaymentLocked { txid } => json!({"txid": txid}),
        C::DetailsTooLong { bytes, max } => json!({"bytes": bytes, "max": max}),
        C::AlreadyContact
        | C::RequestPending
        | C::IsSelf
        | C::ChannelBroken
        | C::ScanExpired
        | C::ScanUnverified
        | C::NoUsername => json!({}),
        C::Shielded(s) => shielded_params(s),
        C::Platform(p) => platform_params(p),
        C::Credits(c) => credits_params(c),
    }
}

fn avatar_params(e: &AvatarError) -> Value {
    match e {
        AvatarError::TooLarge
        | AvatarError::Unsupported
        | AvatarError::FetchFailed
        | AvatarError::HashMismatch
        | AvatarError::UploadUnconfigured => json!({}),
        AvatarError::Platform(p) => platform_params(p),
    }
}

fn credits_params(e: &CreditsError) -> Value {
    match e {
        CreditsError::FundingInsufficient {
            needed,
            available,
            held,
            held_reason,
        } => {
            json!({"needed": needed, "available": available, "held": held, "held_reason": held_reason.map(|r| r.as_str())})
        }
        CreditsError::BelowMinimum { min, .. } => json!({"min": min}),
        CreditsError::CoinsLocked => json!({}),
        CreditsError::MaxHeld { reason } => json!({"reason": reason.as_str()}),
        CreditsError::QuoteChanged
        | CreditsError::TipChanged
        | CreditsError::EarlierWithdrawalUnknown
        | CreditsError::EarlierUnknown
        | CreditsError::CoinsChanged
        | CreditsError::MixingActive
        | CreditsError::MoveRunning
        | CreditsError::PreflightRefused
        | CreditsError::RulesUnsupported => json!({}),
        CreditsError::TopUpPending { txid } => json!({"txid": txid}),
        CreditsError::WithdrawalOutOfRange { min, max } => json!({"min": min, "max": max}),
        CreditsError::WithdrawalLanded { artifact } => json!({"artifact": artifact}),
        CreditsError::MovePending { id } => json!({"id": id}),
        CreditsError::RecipientInvalid { reason } => json!({"reason": reason.as_str()}),
        CreditsError::SendOutOfRange { min } => json!({"min": min}),
        CreditsError::FundPending { txid } => json!({"txid": txid}),
        CreditsError::TooManyInputs { inputs, max } => json!({"inputs": inputs, "max": max}),
        CreditsError::Shielded(s) => shielded_params(s),
        CreditsError::Platform(p) => platform_params(p),
    }
}

fn shielded_params(e: &ShieldedError) -> Value {
    match e {
        ShieldedError::NotActive {
            protocol_version,
            activation_version,
        } => {
            json!({"protocol_version": protocol_version, "activation_version": activation_version})
        }
        ShieldedError::NotSynced { reason } => json!({"reason": reason}),
        ShieldedError::CoinsLocked => json!({}),
        ShieldedError::MaxHeld { reason } => json!({"reason": reason.as_str()}),
        ShieldedError::UnrecordedSpend
        | ShieldedError::TipPending
        | ShieldedError::SpendPending
        | ShieldedError::SpendRefused
        | ShieldedError::MixingActive
        | ShieldedError::NothingToMove
        | ShieldedError::MoveRunning
        | ShieldedError::CoinsChanged => json!({}),
        ShieldedError::CoinsUnconfirmed { coins } => json!({"coins": coins}),
        ShieldedError::InvalidAddress { detail } => json!({"detail": detail}),
        ShieldedError::InsufficientFunds { needed, available } => {
            json!({"needed": needed, "available": available})
        }
        ShieldedError::FundingInsufficient {
            needed,
            available,
            held,
            held_reason,
        } => {
            json!({"needed": needed, "available": available, "held": held, "held_reason": held_reason.map(|r| r.as_str())})
        }
        ShieldedError::BelowMinimum { min, .. } => json!({"min": min}),
        ShieldedError::ShieldPending { txid }
        | ShieldedError::EarlierOpen { txid }
        | ShieldedError::EarlierUnconfirmed { txid }
        | ShieldedError::EarlierArrived { txid }
        | ShieldedError::EarlierUnchecked { txid }
        | ShieldedError::PaidSinceUnread { txid } => json!({"txid": txid}),
        ShieldedError::EarlierStep { artifact, sending } => {
            json!({"artifact": artifact, "sending": sending})
        }
        ShieldedError::PaidSince(review) => json!({"txid": review.txid}),
        ShieldedError::PoolTooSmall { notes, required } => {
            json!({"notes": notes, "required": required})
        }
        ShieldedError::TooManyInputs { inputs, max } => json!({"inputs": inputs, "max": max}),
        ShieldedError::TooManyNotes { notes, max, most } => {
            json!({"notes": notes, "max": max, "most": most})
        }
        ShieldedError::MoveUnderMinimum { min, most } => json!({"min": min, "most": most}),
        ShieldedError::StoreClosed { reason } => json!({"reason": reason.as_str()}),
        ShieldedError::Platform(p) => platform_params(p),
    }
}

macro_rules! facade_error {
    ($($ty:ty => $params:ident),* $(,)?) => {$(
        impl From<$ty> for CliError {
            fn from(e: $ty) -> Self {
                let e = Self::new(e.code(), &e, $params(&e));
                if e.is_task_panic() {
                    return panic_error("an engine task", "the call");
                }
                e
            }
        }
    )*};
}

facade_error!(
    PlatformError => platform_params,
    NameError => name_params,
    InvitationError => invitation_params,
    RegistrationError => registration_params,
    ContactError => contact_params,
    AvatarError => avatar_params,
    CreditsError => credits_params,
    ShieldedError => shielded_params,
);

impl From<VaultError> for CliError {
    fn from(e: VaultError) -> Self {
        Self::new(e.code(), &e, json!({}))
    }
}

/// [`crate::masternodes::send_code`], kept for the process: one string per
/// `SendFailure` variant.
fn send_code_of(f: &SendFailure) -> &'static str {
    static CODES: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let code = crate::masternodes::send_code(f);
    let mut codes = CODES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(known) = codes.get(code.as_str()) {
        return known;
    }
    let code: &'static str = Box::leak(code.into_boxed_str());
    codes.insert(code);
    code
}

impl From<EngineError> for CliError {
    fn from(e: EngineError) -> Self {
        match e {
            EngineError::Vault(v) => v.into(),
            EngineError::Contact(c) => c.into(),
            e if e.is_task_panic() => panic_error("an engine task", "the call"),
            EngineError::Send(f) => {
                let code = send_code_of(&f);
                let mut params = json!({"kind": code.trim_start_matches("send.")});
                if let Some(reason) = crate::pay::send_failure_reason(&f) {
                    params["reason"] = json!(reason);
                }
                Self::new(code, EngineError::Send(f), params)
            }
            e => Self::new(e.code(), &e, json!({})),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        EngineError::from(e).into()
    }
}

/// A picture file (`--file`, `--avatar-file`): read up to one byte over
/// the engine's 5 MiB cap, so a larger file (or `/dev/zero`) is
/// `avatar.too_large` without being read whole.
fn read_picture(path: &Path) -> Result<Vec<u8>, CliError> {
    use std::io::Read as _;
    const CAP: u64 = (5 << 20) + 1;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(CAP)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The line a command prints.
pub(crate) fn envelope(result: &Result<Value, CliError>) -> Value {
    match result {
        Ok(v) => json!({"ok": true, "result": v}),
        Err(e) => json!({
            "ok": false,
            "error": {"code": e.code, "message": e.message, "params": e.params},
        }),
    }
}

fn out<T: Serialize>(value: T) -> Result<Value, CliError> {
    serde_json::to_value(value).map_err(|e| CliError::detail("internal", e.to_string()))
}

/// The largest bearer input read; a link or a scanned payload is far
/// smaller.
const MAX_SECRET: usize = 16 * 1024;

/// Reads a bearer input into one zeroized buffer that never reallocates.
/// Errors never quote it.
fn read_secret(input: &SecretInput, stdin: &mut dyn Read) -> Result<BearerSecret, CliError> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_SECRET + 1));
    let limit = (MAX_SECRET + 1) as u64;
    match &input.input_file {
        Some(path) => std::fs::File::open(path)?
            .take(limit)
            .read_to_end(&mut bytes)?,
        None => stdin.take(limit).read_to_end(&mut bytes)?,
    };
    if bytes.len() > MAX_SECRET {
        return Err(CliError::invalid(format!(
            "the input is over {MAX_SECRET} bytes"
        )));
    }
    let end = bytes.trim_ascii_end().len();
    bytes.truncate(end);
    let start = bytes.len() - bytes.trim_ascii_start().len();
    bytes.drain(..start);
    if bytes.is_empty() {
        return Err(CliError::invalid("the input is empty"));
    }
    Ok(BearerSecret::from_utf8(bytes)?)
}

struct Ctx<'a> {
    engine: &'a Engine,
    session: &'a Arc<NetworkSession>,
    passphrase: Option<&'a Zeroizing<Vec<u8>>>,
    wallet: Option<String>,
}

impl Ctx<'_> {
    fn block_on<F: std::future::Future>(&self, fut: F) -> F::Output {
        self.engine.block_on(fut)
    }

    fn dashpay(&self) -> Result<Arc<DashPay>, CliError> {
        let id = match &self.wallet {
            Some(w) => wallet_id(w).map_err(CliError::invalid)?,
            None => crate::first_wallet(self.session)?,
        };
        Ok(self.session.dashpay(id))
    }

    /// A `PlatformOp` grant for the wallet with `caps`.
    fn platform_op(&self, dp: &DashPay, caps: GrantRequest) -> Result<String, CliError> {
        let purpose = GrantPurpose::PlatformOp {
            max_duffs: caps.max_duffs,
            max_credits: caps.max_credits,
        };
        self.grant(dp, purpose)
    }

    /// [`Self::platform_op`] for `payment` alone.
    fn platform_payment(
        &self,
        dp: &DashPay,
        caps: GrantRequest,
        payment: PlatformPayment,
    ) -> Result<String, CliError> {
        #[cfg(test)]
        if TEST_WITHDRAW.with_borrow(Option::is_some) {
            return Ok("grant".into());
        }
        let grant = self.platform_op(dp, caps)?;
        (self.session).bind_platform_grant(dp.wallet_id(), &grant, payment);
        Ok(grant)
    }

    fn withdraw_quote(
        &self,
        dp: &DashPay,
        identity: String,
        amount: WithdrawAmount,
    ) -> Result<WithdrawQuote, CreditsError> {
        #[cfg(test)]
        if TEST_WITHDRAW.with_borrow(Option::is_some) {
            return Ok(WithdrawQuote {
                credits: 1_000_000_000,
                fee_credits: 1,
                expected_duffs: 999_810,
                grant: GrantRequest {
                    max_duffs: 0,
                    max_credits: 1_000_000_001,
                },
            });
        }
        self.block_on(dp.withdraw_quote(identity, amount))
    }

    fn withdraw(
        &self,
        dp: &DashPay,
        (identity, to): (String, String),
        amount: WithdrawAmount,
        grant: String,
    ) -> Result<(WithdrawOutcome, OnceOut), CreditsError> {
        #[cfg(test)]
        if let Some(answer) = TEST_WITHDRAW.with_borrow_mut(|w| w.as_mut().map(|w| w())) {
            return answer;
        }
        let out = self.block_on(dp.withdraw(identity, to, amount, grant))?;
        let outcome = out.outcome().clone();
        let once_out = Box::new(|| drop(crate::teardown::wait(out.delivered())));
        Ok((outcome, once_out))
    }

    /// The grant `discover_identities` takes.
    fn identity_scan(&self, dp: &DashPay) -> Result<String, CliError> {
        self.grant(dp, GrantPurpose::IdentityScan)
    }

    fn grant(&self, dp: &DashPay, purpose: GrantPurpose) -> Result<String, CliError> {
        let grant = self.session.vault().authorize(
            purpose,
            Some(&dp.wallet_id().0),
            credential(self.session, self.passphrase),
        )?;
        Ok(grant.id)
    }
}

/// Set once the command's JSON line is printed, so `main` prints one for a
/// failure before the command ran.
static REPORTED: AtomicBool = AtomicBool::new(false);

/// The answer a poisoned session still owes its last request (with the
/// request's `id`). It is written after `main` wiped the passphrase, as
/// the write may block.
type Owed = (Option<request::Id>, Result<Value, CliError>);
static OWED: std::sync::Mutex<Option<Owed>> = std::sync::Mutex::new(None);

/// What the engine is told once an answer is written and flushed: until then a
/// withdrawal that went through stays stored, and the next start tells it.
type OnceOut = Box<dyn FnOnce() + Send>;

thread_local! {
    static ONCE_OUT: std::cell::Cell<Option<OnceOut>> = const { std::cell::Cell::new(None) };
}

/// Whether the command's answer has to be out before the engine shuts down
/// ([`report_early`]).
pub fn reports_early() -> bool {
    let owed = ONCE_OUT.take();
    let early = owed.is_some();
    ONCE_OUT.set(owed);
    early
}

/// Writes a withdrawal's answer while the engine still runs, and tells the engine once
/// it is out. [`report`] prints none then.
pub fn report_early(result: &Result<Value, CliError>) {
    REPORTED.store(true, Ordering::SeqCst);
    let written = answer(&mut std::io::stdout().lock(), None, result);
    told(result, &written);
}

/// `result` was written, or not: tells the engine where it was.
fn told(result: &Result<Value, CliError>, written: &std::io::Result<()>) {
    if let Some(once_out) = ONCE_OUT.take()
        && result.is_ok()
        && written.is_ok()
    {
        crate::teardown::tell(once_out);
    }
}

/// Prints one line, best effort: a broken stdout must not turn the exit
/// into a panic. Only the first line counts ([`REPORTED`]).
fn print_line(line: &Value) {
    if !REPORTED.swap(true, Ordering::SeqCst) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }
}

/// Unlocks the vault if a passphrase was given, then runs `cmd`. `main`
/// prints the result with [`report`] after the engine shut down, or with
/// [`report_abandoned`] if it abandoned the engine ([`crate::teardown`]).
pub fn run(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    passphrase: Option<&Zeroizing<Vec<u8>>>,
    cmd: DashPayCommand,
) -> Result<Value, CliError> {
    let base = Ctx {
        engine,
        session,
        passphrase,
        wallet: None,
    };
    let result = crate::unlock(engine, session, passphrase)
        .map_err(CliError::from)
        .and_then(|()| exec(&base, cmd, &mut ZeroStdin::new(), &mut std::io::stdout()));
    // An abandoned engine is left alone: nothing more starts on its way
    // out (a refused `-spawn-fail` thread has also used up the process's
    // threads).
    #[cfg(debug_assertions)]
    if injected_fault("stall") && crate::teardown::abandoned().is_none() {
        wedge_engine(session);
    }
    result
}

/// Prints the command's JSON line; the error is returned for the exit
/// status. `teardown` (the engine's shutdown) never changes the line: a
/// write that succeeded is reported as such, and a failed shutdown is a
/// warning on stderr.
pub fn report(result: Result<Value, CliError>, teardown: Result<(), String>) -> Result<(), String> {
    if let Err(e) = teardown {
        eprintln!("warning: {e}");
    }
    print_line(&envelope(&result));
    result.map(drop).map_err(|e| e.message)
}

/// The lines of an abandoned engine's forced exit, written once `main`
/// wiped the passphrase: the answer a poisoned session owes, then the
/// result's line, unless that is out ([`report_early`]). Best effort: an error
/// changes nothing. A write blocks
/// while stdout is full and nobody reads it (callers must drain stdout).
pub fn report_abandoned(result: &Result<Value, CliError>) {
    if REPORTED.load(Ordering::SeqCst) {
        return;
    }
    write_abandoned(&mut std::io::stdout().lock(), result);
}

fn write_abandoned(out: &mut dyn Write, result: &Result<Value, CliError>) {
    REPORTED.store(true, Ordering::SeqCst);
    let owed = OWED.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some((id, answer_to)) = owed {
        let _ = answer(out, id.as_ref(), &answer_to);
    }
    let _ = answer(out, None, result);
}

/// Debug builds under fault injection: says on stderr whether `main` wiped
/// the passphrase it held before its forced exit (which runs no
/// destructor).
pub fn report_wiped(passphrase: Option<&Zeroizing<Vec<u8>>>) {
    #[cfg(debug_assertions)]
    if std::env::var_os("DWCLI_FAULT_INJECT").is_some() {
        let state = match passphrase {
            None => "absent",
            Some(p) if p.is_empty() => "wiped",
            Some(_) => "held",
        };
        eprintln!("dwcli: forced exit, passphrase {state}");
    }
    #[cfg(not(debug_assertions))]
    let _ = passphrase;
}

/// The JSON line for a DashPay command that failed before it ran (the
/// passphrase file, the data root, opening the network), unless one was
/// printed.
pub fn report_setup_failure(message: &str) {
    let e = CliError::detail("setup", message.to_string());
    print_line(&envelope(&Err(e)));
}

/// The line for a DashPay command under `--no-platform`, printed before
/// anything is opened.
pub fn refuse_no_platform() -> Result<(), String> {
    let off = PlatformError::FeatureOff {
        feature: "platform".into(),
    };
    report(Err(off.into()), Ok(()))
}

/// The JSON line after a panic in a one-shot command, unless one was
/// printed. The panic hook prints only where it happened.
pub fn report_panic() {
    print_line(&envelope(&Err(panic_error("dwcli", "the command"))));
}

/// What a panic answers: `internal`, saying the outcome is unknown (a write
/// may or may not have gone through) and never quoting the payload.
pub(crate) fn panic_error(who: &str, what: &str) -> CliError {
    let mut e = CliError::detail(
        "internal",
        format!("{who} panicked; {what}'s outcome is unknown"),
    );
    e.panicked = true;
    e
}

/// The panic hook for DashPay commands: the payload may quote an input, so
/// only the location is printed.
pub fn quiet_panics() {
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map_or_else(
            || "unknown".into(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        eprintln!("dwcli: panic at {at} (message withheld)");
    }));
}

/// clap's rendering quotes the arguments it refuses, which may be a bearer
/// input: this names the error kind and, where clap gives them, the
/// arguments involved, never a value.
pub(crate) fn clap_error_text(e: &clap::Error) -> String {
    use clap::error::{ContextKind, ContextValue, ErrorKind as K};
    let mut text = e.kind().to_string();
    let names_args = matches!(
        e.kind(),
        K::InvalidValue
            | K::ValueValidation
            | K::MissingRequiredArgument
            | K::ArgumentConflict
            | K::TooManyValues
            | K::TooFewValues
            | K::WrongNumberOfValues
            | K::NoEquals
    );
    if names_args {
        for (kind, value) in e.context() {
            if matches!(kind, ContextKind::InvalidArg | ContextKind::PriorArg) {
                match value {
                    ContextValue::String(name) => text += &format!(": {name}"),
                    ContextValue::Strings(names) => text += &format!(": {}", names.join(", ")),
                    _ => {}
                }
            }
        }
    }
    text
}

#[cfg(test)]
thread_local! {
    /// A test's `DWCLI_FAULT_INJECT`, for this thread only.
    static TEST_FAULT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };

    /// What the engine answers each withdrawal a test asks it for. It quotes and
    /// approves any then, without Platform.
    static TEST_WITHDRAW: std::cell::RefCell<Option<TestWithdraw>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
type TestWithdraw = Box<dyn FnMut() -> Result<(WithdrawOutcome, OnceOut), CreditsError>>;

/// Debug builds only, `DWCLI_FAULT_INJECT`: with `panic`, `dashpay status`
/// panics (with a bearer-shaped payload the hooks must withhold); with
/// `task-panic` an engine task it runs does, and with `spv-task-panic` one
/// that `--spv`'s start runs first. A `-poison` suffix also makes the
/// health probe panic, and `-wedge` (after a task panic) then blocks every
/// engine worker, so the probe times out. `stall` blocks every engine
/// worker after any DashPay command, with no panic, so only the shutdown's
/// deadline ends the process. `withdrawn` answers `identity withdraw` as one
/// that went through, with nothing sent, and `withdrawn-stall` then stalls. A
/// `-spawn-fail` suffix starts no teardown
/// thread (see `teardown`).
#[cfg(debug_assertions)]
fn injected_fault(point: &str) -> bool {
    #[cfg(test)]
    let fault = TEST_FAULT.get().map(String::from);
    #[cfg(not(test))]
    let fault = None;
    let Some(v) = fault.or_else(|| std::env::var("DWCLI_FAULT_INJECT").ok()) else {
        return false;
    };
    match point {
        "withdrawn" => v.starts_with(point),
        "stall" if v == "withdrawn-stall" => true,
        "poison" | "wedge" => v.ends_with(&format!("-{point}")),
        _ => {
            v.split_once("-poison")
                .or(v.split_once("-wedge"))
                .or(v.split_once("-spawn-fail"))
                .map_or(&*v, |(f, _)| f)
                == point
        }
    }
}

/// Blocks every worker of the engine runtime: parks tasks until one no
/// longer starts. The threads that spawned them are left behind. A thread
/// that cannot start ends it, without a panic.
#[cfg(debug_assertions)]
fn wedge_engine(session: &Arc<NetworkSession>) {
    while park_engine_task(session)
        .is_some_and(|task| task.started.recv_timeout(Duration::from_secs(1)).is_ok())
    {}
}

/// An engine task that parks its worker for good: `queued` once the
/// runtime has it, `started` once a worker runs it.
#[cfg(debug_assertions)]
struct Parked {
    #[cfg_attr(not(test), allow(dead_code))]
    queued: std::sync::mpsc::Receiver<()>,
    started: std::sync::mpsc::Receiver<()>,
}

/// Hands the engine runtime one [`Parked`] task, from a thread that is
/// left behind. `None` when that thread cannot start.
#[cfg(debug_assertions)]
fn park_engine_task(session: &Arc<NetworkSession>) -> Option<Parked> {
    let (queued_tx, queued) = std::sync::mpsc::channel();
    let (started_tx, started) = std::sync::mpsc::channel();
    let session = Arc::clone(session);
    std::thread::Builder::new()
        .spawn(move || {
            let mut task = std::pin::pin!(session.run_on_engine(async move {
                let _ = started_tx.send(());
                loop {
                    std::thread::park();
                }
            }));
            crate::teardown::wait(std::future::poll_fn(|cx| {
                let polled = std::future::Future::poll(task.as_mut(), cx);
                let _ = queued_tx.send(());
                polled
            }))
        })
        .ok()?;
    Some(Parked { queued, started })
}

/// The injected `dashpay status` faults (see [`injected_fault`]).
#[cfg(debug_assertions)]
fn inject_status_faults(ctx: &Ctx, cmd: &DashPayCommand) -> Result<(), CliError> {
    let status = matches!(
        cmd,
        DashPayCommand::Dashpay {
            cmd: StatusCmd::Status,
            ..
        }
    );
    if status && injected_fault("panic") {
        panic!("injected fault carrying dashpay://invite?pk=PANIC-SECRET");
    }
    if status && injected_fault("task-panic") {
        panic_engine_task(ctx.engine, ctx.session)?;
    }
    Ok(())
}

/// The injected `--spv` start fault (see [`injected_fault`]).
#[cfg(debug_assertions)]
pub(crate) fn inject_spv_start_fault(
    engine: &Engine,
    session: &Arc<NetworkSession>,
) -> Result<(), EngineError> {
    if injected_fault("spv-task-panic") {
        panic_engine_task(engine, session)?;
    }
    Ok(())
}

/// Runs an engine task that panics, then wedges the engine if asked.
#[cfg(debug_assertions)]
fn panic_engine_task(engine: &Engine, session: &Arc<NetworkSession>) -> Result<(), EngineError> {
    let panicked = engine.block_on(session.run_on_engine::<(), _>(async {
        panic!("injected task fault carrying dashpay://invite?pk=PANIC-SECRET")
    }));
    if injected_fault("wedge") {
        wedge_engine(session);
    }
    panicked
}

/// Whether the health probe is to fail on purpose (debug builds' fault
/// injection, `-poison`).
pub(crate) fn probe_fault() -> bool {
    #[cfg(debug_assertions)]
    {
        injected_fault("poison")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

fn common(cmd: &mut DashPayCommand) -> &mut Common {
    match cmd {
        DashPayCommand::Dashpay { common, .. }
        | DashPayCommand::Identity { common, .. }
        | DashPayCommand::Name { common, .. }
        | DashPayCommand::Contact { common, .. }
        | DashPayCommand::PayContact { common, .. }
        | DashPayCommand::Profile { common, .. }
        | DashPayCommand::Invite { common, .. }
        | DashPayCommand::PlatformAddr { common, .. }
        | DashPayCommand::Shielded { common, .. } => common,
    }
}

/// Runs `cmd`; its `--wallet` overrides `base`'s (a session's).
fn exec(
    base: &Ctx,
    mut cmd: DashPayCommand,
    stdin: &mut dyn BufRead,
    stdout: &mut dyn Write,
) -> Result<Value, CliError> {
    let (engine, session) = (base.engine, base.session);
    let common = common(&mut cmd);
    let ctx = Ctx {
        engine,
        session,
        passphrase: base.passphrase,
        wallet: common.wallet.clone().or_else(|| base.wallet.clone()),
    };
    let spv = common.spv;
    if spv {
        // `start_spv` returns while the DashPay bring-up runs.
        crate::pay::spv_running_within(engine, session, SPV_START_TIMEOUT)?
            .map_err(EngineError::Spv)?;
    }
    let result = match cmd {
        DashPayCommand::Dashpay {
            cmd: StatusCmd::Session,
            ..
        } => session_loop(&ctx, stdin, stdout),
        cmd => dispatch(&ctx, cmd, stdin),
    };
    // Requests in a session take no `--spv`: this is a one-shot command or
    // the session itself. An abandoned engine is not stopped.
    if spv
        && crate::teardown::abandoned().is_none()
        && let Err(e) = crate::teardown::stop_spv(session, probe_fault())
    {
        // The result stands: a write that went through must not read as
        // failed (and be retried). Best effort: a panic here would drop the
        // engine on this thread.
        let _ = writeln!(std::io::stderr(), "warning: stopping SPV: {e}");
    }
    result
}

/// How long `--spv` waits for SPV to run (the DashPay bring-up before it
/// takes up to 20 s).
const SPV_START_TIMEOUT: Duration = Duration::from_secs(60);

/// A request's argument list, parsed as a DashPay command.
#[derive(Parser)]
#[command(name = "dwcli", no_binary_name = true)]
struct RequestArgs {
    #[command(subcommand)]
    cmd: DashPayCommand,
}

/// The longest `dashpay session` request line, without its line ending.
const MAX_LINE: usize = 64 * 1024;

fn session_loop(
    ctx: &Ctx,
    stdin: &mut dyn BufRead,
    stdout: &mut dyn Write,
) -> Result<Value, CliError> {
    // One buffer that never reallocates (the limit, plus CR LF), zeroed
    // between lines: it carries bearer inputs.
    let mut line = Zeroizing::new(Vec::with_capacity(MAX_LINE + 2));
    let mut requests = 0u64;
    loop {
        line.zeroize();
        let read = (&mut *stdin)
            .take(MAX_LINE as u64 + 2)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        let ended = line.last() == Some(&b'\n');
        if !ended && line.len() == MAX_LINE + 2 {
            // The rest of an over-long line. A chunk that already ends in
            // LF has consumed its line: skipping would eat the next one.
            stdin.skip_until(b'\n')?;
        }
        let mut content = &line[..];
        if ended {
            content = &content[..content.len() - 1];
            content = content.strip_suffix(b"\r").unwrap_or(content);
        }
        if content.len() <= MAX_LINE && content.trim_ascii().is_empty() {
            continue;
        }
        requests += 1;
        let (id, result) = session_line(ctx, content);
        let poisoned = result.as_ref().is_err_and(CliError::is_panic)
            && !crate::teardown::healthy(ctx.session, probe_fault());
        if poisoned {
            // `main` exits without the engine's shutdown, which may never
            // finish, and writes this answer once it wiped the passphrase
            // ([`report_abandoned`]).
            *OWED.lock().unwrap_or_else(|p| p.into_inner()) = Some((id, result));
            crate::teardown::abandon("the engine failed its health probe after a panic");
            return Err(CliError::new(
                "session_poisoned",
                "the engine failed its health probe after a panic; the session ends",
                json!({}),
            ));
        }
        let written = answer(stdout, id.as_ref(), &result);
        told(&result, &written);
        written?;
        if let Some(why) = crate::teardown::abandoned() {
            // The answer is out, and nothing more is asked of this engine.
            return Err(CliError::new("session_poisoned", why, json!({})));
        }
    }
    Ok(json!({"requests": requests}))
}

/// Writes and flushes one answer line, with the request's `id` written
/// from its zeroizing buffer.
fn answer(
    stdout: &mut dyn Write,
    id: Option<&request::Id>,
    result: &Result<Value, CliError>,
) -> std::io::Result<()> {
    let answer = envelope(result).to_string();
    match id {
        Some(id) => {
            let open = answer.strip_suffix('}').expect("an answer is an object");
            write!(stdout, r#"{open},"id":"#)?;
            id.write_json(stdout)?;
            writeln!(stdout, "}}")?;
        }
        None => writeln!(stdout, "{answer}")?,
    }
    stdout.flush()
}

/// Runs one request line (without its line ending): its `id`, if it has
/// one, and its result. A panic in the request is caught and answered.
fn session_line(ctx: &Ctx, line: &[u8]) -> (Option<request::Id>, Result<Value, CliError>) {
    if line.len() > MAX_LINE {
        let over = format!("request line over {MAX_LINE} bytes");
        return (None, Err(CliError::invalid(over)));
    }
    let request::Parsed { id, request } = request::parse(line);
    let result = request.map_err(CliError::invalid).and_then(|req| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session_request(ctx, req)))
            .unwrap_or_else(|_| Err(panic_error("dwcli", "the request")))
    });
    (id, result)
}

fn session_request(ctx: &Ctx, req: request::Request) -> Result<Value, CliError> {
    // Nothing reaches clap, which copies it, before the grammar admits it.
    grammar::check(&req.args).map_err(|why| CliError::invalid(format!("bad arguments: {why}")))?;
    let mut cmd = RequestArgs::try_parse_from(req.args.iter().map(|a| a.as_str()))
        .map_err(|e| CliError::invalid(format!("bad arguments: {}", clap_error_text(&e))))?
        .cmd;
    if common(&mut cmd).spv {
        return Err(CliError::invalid(
            "--spv is the session's option, not a request's",
        ));
    }
    if matches!(
        cmd,
        DashPayCommand::Dashpay {
            cmd: StatusCmd::Session,
            ..
        }
    ) {
        return Err(CliError::invalid("a session cannot nest"));
    }
    let input = req.input.as_ref().map_or(&b""[..], |s| s.as_bytes());
    exec(ctx, cmd, &mut &input[..], &mut std::io::sink())
}

fn dispatch(ctx: &Ctx, cmd: DashPayCommand, stdin: &mut dyn Read) -> Result<Value, CliError> {
    #[cfg(debug_assertions)]
    inject_status_faults(ctx, &cmd)?;
    match cmd {
        DashPayCommand::Dashpay { cmd, .. } => status_cmd(ctx, cmd),
        DashPayCommand::Identity { cmd, .. } => identity_cmd(ctx, cmd),
        DashPayCommand::Name { cmd, .. } => name_cmd(ctx, cmd),
        DashPayCommand::Contact { cmd, .. } => contact_cmd(ctx, cmd, stdin),
        DashPayCommand::PayContact {
            who,
            contact,
            amount,
            subtract_fee,
            note,
            accept,
            cancel,
            ..
        } => {
            let dp = ctx.dashpay()?;
            let recipient = ContactRecipient {
                identity: who.or_main(&dp)?,
                contact,
                amount,
                subtract_fee,
                note,
            };
            pay_contact(ctx, &dp, recipient, accept, cancel)
        }
        DashPayCommand::Profile { cmd, .. } => profile_cmd(ctx, cmd),
        DashPayCommand::Invite { cmd, .. } => invite_cmd(ctx, cmd, stdin),
        DashPayCommand::PlatformAddr { cmd, .. } => platform_addr_cmd(ctx, cmd),
        DashPayCommand::Shielded { cmd, .. } => shielded_cmd(ctx, cmd),
    }
}

/// `amount` to sign: everything as its quote showed it, or nothing.
fn quoted_amount(amount: WithdrawAmount, credits: u64, grant: GrantRequest) -> WithdrawAmount {
    match amount {
        WithdrawAmount::All => WithdrawAmount::QuotedAll {
            credits,
            max_credits: grant.max_credits,
        },
        amount => amount,
    }
}

fn quoted_move_amount(quote: &MoveToCoreQuote, amount: WithdrawAmount) -> WithdrawAmount {
    // A held exit moves exactly its quoted withdrawal, or nothing.
    match quote.exit_of {
        Some(_) => WithdrawAmount::Credits {
            credits: quote.withdrawal_credits,
        },
        None => quoted_amount(amount, quote.withdrawal_credits, quote.grant),
    }
}

fn platform_addr_cmd(ctx: &Ctx, cmd: PlatformAddrCmd) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        PlatformAddrCmd::Status => out(ctx.block_on(dp.platform_addresses())?),
        PlatformAddrCmd::Activity => out(ctx.block_on(dp.platform_activity())?),
        PlatformAddrCmd::Incoming => out(ctx.block_on(dp.incoming_transfers())?),
        PlatformAddrCmd::Sync => out(ctx.block_on(dp.sync_platform_addresses())?),
        PlatformAddrCmd::MoveToCore {
            credits,
            all: _,
            quote_only,
        } => {
            let amount = credits.map_or(WithdrawAmount::All, |credits| WithdrawAmount::Credits {
                credits,
            });
            // What this read shows of a move a stopped run left pending is stored,
            // so asking again later settles it. The quote makes its own read.
            if let Err(e) = ctx.block_on(dp.platform_activity()) {
                eprintln!("warning: reading the activity before the quote: {e}");
            }
            let quote = ctx.block_on(dp.move_to_core_quote(amount))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            let amount = quoted_move_amount(&quote, amount);
            let ask = (quote.to.clone(), quote.exit_of.clone());
            let outcome =
                ctx.block_on(dp.move_to_core(amount, ask.0, ask.1, grant, None, MovePurpose::Own))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        #[cfg(feature = "platform-addr-fund")]
        PlatformAddrCmd::Fund { duffs } => {
            let address = ctx.grant(
                &dp,
                GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits: 1,
                },
            )?;
            let spend = ctx.grant(
                &dp,
                GrantPurpose::Spend {
                    max_duffs: duffs.saturating_add(FUND_FEE_ALLOWANCE),
                },
            )?;
            let funded =
                ctx.session
                    .fund_platform_addresses_for_test(dp.wallet_id(), duffs, address, spend);
            out(ctx.block_on(funded)?)
        }
    }
}

/// A sync pass that reports a failure, as the command's error.
fn synced(status: &ShieldedStatus) -> Result<(), CliError> {
    if !status.last_pass_failed {
        return Ok(());
    }
    Err(CliError::new(
        "shielded.sync_failed",
        "the Shielded sync pass failed",
        json!({ "reason": status.last_pass_failure_reason }),
    ))
}

fn shielded_cmd(ctx: &Ctx, cmd: ShieldedCmd) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        ShieldedCmd::Status => out(ctx.block_on(dp.shielded_status())?),
        ShieldedCmd::Sync => out(ctx.block_on(dp.shielded_sync())?),
        ShieldedCmd::Fundraising { reveal_viewing_key } => {
            let mut fundraising = ctx.block_on(dp.shielded_fundraising())?;
            if fundraising.received_notes.is_none() {
                synced(&ctx.block_on(dp.shielded_sync())?)?;
                fundraising = ctx.block_on(dp.shielded_fundraising())?;
            }
            if !reveal_viewing_key {
                return out(fundraising);
            }
            let grant = ctx.grant(&dp, GrantPurpose::RevealSecret)?;
            let key = ctx.block_on(dp.reveal_shielded_viewing_key(grant))?;
            let mut shown = out(fundraising)?;
            shown["viewing_key"] = Value::from(key.key.as_str());
            Ok(shown)
        }
        ShieldedCmd::Address { new: false } => out(ctx.block_on(dp.shielded_receive_address())?),
        ShieldedCmd::Address { new: true } => out(ctx.block_on(dp.shielded_new_address())?),
        ShieldedCmd::Shield { duffs, quote_only } => {
            let amount = dw_engine::platform::FundAmount::Duffs { duffs };
            let quote = ctx.block_on(dp.shield_quote(amount))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            let outcome = ctx.block_on(dp.shield_from_core(amount, grant, None))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        ShieldedCmd::ShieldResume { txid } => {
            // As `identity top-up-resume`: the apply signs with the lock's
            // funding key, which a funding budget unlocks; it spends none.
            let grant = ctx.platform_op(
                &dp,
                GrantRequest {
                    max_duffs: 1,
                    max_credits: 0,
                },
            )?;
            out(ctx.block_on(dp.resume_shield(txid, grant))?)
        }
        ShieldedCmd::Send {
            to,
            credits,
            memo,
            quote_only,
            confirm_unrecorded,
        } => {
            let quote = ctx.block_on(dp.shielded_send_quote(to.clone(), credits))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let payment = PlatformPayment::shielded(&to, credits);
            let grant = ctx.platform_payment(&dp, quote.grant, payment)?;
            let outcome = ctx.block_on(dp.shielded_send(
                to,
                credits,
                memo,
                grant,
                dw_engine::platform::ShieldedSendOptions {
                    confirm_unrecorded,
                    tip: None,
                    invoice: None,
                    accept_earlier: Vec::new(),
                },
                None,
            ))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        ShieldedCmd::Unshield {
            credits,
            to,
            quote_only,
            confirm_unrecorded,
        } => {
            let quote = ctx.block_on(dp.unshield_quote(credits, to.clone()))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = match &to {
                Some(to) => {
                    let payment = PlatformPayment::core(to, credits);
                    ctx.platform_payment(&dp, quote.grant, payment)?
                }
                None => ctx.platform_op(&dp, quote.grant)?,
            };
            let outcome = ctx.block_on(dp.unshield_to_core(
                credits,
                to,
                grant,
                confirm_unrecorded,
                MovePurpose::Own,
                None,
            ))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        ShieldedCmd::UnshieldToPlatform {
            credits,
            to,
            quote_only,
            confirm_unrecorded,
        } => {
            let quote = ctx.block_on(dp.unshield_to_platform_quote(credits, to.clone()))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            let outcome = ctx.block_on(dp.unshield_to_platform(
                credits,
                to,
                grant,
                confirm_unrecorded,
                None,
                None,
            ))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        ShieldedCmd::Move {
            to,
            credits,
            max,
            quote_only,
            confirm_unrecorded,
            locked,
        } => {
            let (to, kind) = match to.as_str() {
                "core" => (ShieldedMoveTo::Core, ShieldedSpendKind::Core),
                _ => (ShieldedMoveTo::Platform, ShieldedSpendKind::Platform),
            };
            if credits.is_none() && !max {
                return Err(CliError::invalid("give --credits or --max"));
            }
            if locked {
                ctx.session.lock_vault_sync()?;
            }
            let credits = match credits {
                Some(credits) => credits,
                None => ctx.block_on(dp.shielded_most(kind))?.whole,
            };
            let quote = ctx.block_on(dp.shielded_move_quote(to, credits))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            let started = std::time::Instant::now();
            let own = MoveFor::Own(ReviewedMove {
                total_credits: quote.total_credits,
                expected_duffs: quote.expected_duffs,
                transitions: quote.transitions,
            });
            let outcome =
                ctx.block_on(dp.shielded_move(to, credits, grant, confirm_unrecorded, None, own))?;
            let seconds = started.elapsed().as_secs_f64();
            Ok(json!({"quote": quote, "outcome": outcome, "seconds": seconds}))
        }
        ShieldedCmd::History { offset, limit } => {
            out(ctx.block_on(dp.shielded_history(offset, limit))?)
        }
    }
}

fn status_cmd(ctx: &Ctx, cmd: StatusCmd) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        StatusCmd::Session => unreachable!("exec runs the session"),
        StatusCmd::Status => out(dp.status()?),
        StatusCmd::Sync => out(ctx.block_on(dp.sync_now())?),
        StatusCmd::SyncStatus => out(dp.sync_status()?),
        StatusCmd::Leases => {
            let wallet = dp.wallet_id().to_string();
            let leases = ctx.session.leases()?;
            out(leases
                .into_iter()
                .filter(|l| l.wallet_id == wallet)
                .collect::<Vec<_>>())
        }
        StatusCmd::DispatchStatus { artifact } => out(ctx.block_on(dp.dispatch_status(artifact))?),
        StatusCmd::Events { who, cursor, limit } => {
            out(ctx.block_on(dp.events(who.or_main(&dp)?, cursor, limit))?)
        }
        StatusCmd::Unread { who } => out(dp.unread_count(who.or_main(&dp)?)?),
        StatusCmd::MarkRead { who, up_to } => {
            out(ctx.block_on(dp.mark_read(who.or_main(&dp)?, up_to))?)
        }
    }
}

/// The initial profile of a registration, with its avatar prepared from
/// `--avatar-url`.
fn initial_profile(
    ctx: &Ctx,
    dp: &DashPay,
    reg: &RegistrationArgs,
) -> Result<Option<InitialProfile>, CliError> {
    if reg.display_name.is_none() && reg.public_message.is_none() && reg.avatar_url.is_none() {
        return Ok(None);
    }
    let avatar_candidate = match &reg.avatar_url {
        Some(url) => Some(
            ctx.block_on(dp.prepare_avatar(AvatarSource::Url { url: url.clone() }))?
                .id,
        ),
        None => None,
    };
    Ok(Some(InitialProfile {
        display_name: reg.display_name.clone(),
        public_message: reg.public_message.clone(),
        avatar_candidate,
    }))
}

/// Quote, authorize and start a registration: `{"quote", "draft"}`, or
/// `{"quote"}` with `--quote-only`.
fn register(
    ctx: &Ctx,
    dp: &DashPay,
    reg: RegistrationArgs,
    funding: RegistrationFunding,
) -> Result<Value, CliError> {
    let mut req = RegistrationRequest {
        identity_only: false,
        initial_profile: initial_profile(ctx, dp, &reg)?,
        label: reg.label,
        temporary_label: reg.temporary_label,
        funding,
    };
    let quote = ctx.block_on(dp.registration_quote(req.clone()))?;
    if let RegistrationFunding::Shielded { denomination } = &mut req.funding {
        *denomination = (quote.readiness.as_ref())
            .and_then(|r| r.denomination)
            .unwrap_or_default();
    }
    let caps = quote.grant;
    let mut result = json!({"quote": quote});
    if !reg.quote_only {
        let grant = ctx.platform_op(dp, caps)?;
        let draft = if reg.past_unknown_funding.is_empty() {
            ctx.block_on(dp.start_registration(req, grant))?
        } else {
            let past = reg.past_unknown_funding;
            ctx.block_on(dp.start_registration_past_unknown_funding(req, grant, past))?
        };
        result["draft"] = draft.into();
    }
    Ok(result)
}

/// `e`, and how to go on where it tells of an earlier withdrawal. No option goes past
/// one: given again with an interrupted command it would pass the newer one too.
fn withdraw_error(e: CreditsError) -> CliError {
    let earlier = matches!(
        e,
        CreditsError::WithdrawalLanded { .. }
            | CreditsError::EarlierWithdrawalUnknown
            | CreditsError::EarlierUnknown
    );
    let mut e = CliError::from(e);
    if earlier {
        e.message += ". Check it first. Within one `dwcli dashpay session` it is told \
                      once: asked again there, the withdrawal goes on";
    }
    e
}

fn identity_cmd(ctx: &Ctx, cmd: IdentityCmd) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        IdentityCmd::List => out(dp.identities()?),
        IdentityCmd::Show { who } => out(ctx.block_on(dp.identity_detail(who.or_main(&dp)?))?),
        IdentityCmd::SetMain { identity } => out(ctx.block_on(dp.set_main_identity(identity))?),
        IdentityCmd::Balance { who } => out(ctx.block_on(dp.refresh_balance(who.or_main(&dp)?))?),
        IdentityCmd::Discover => {
            let grant = ctx.identity_scan(&dp)?;
            out(ctx.block_on(dp.discover_identities(grant))?)
        }
        IdentityCmd::Refresh { all: true, .. } => out(ctx.block_on(dp.refresh_identities())?),
        IdentityCmd::Refresh { who, .. } => {
            out(ctx.block_on(dp.refresh_identity(who.or_main(&dp)?))?)
        }
        IdentityCmd::Find { query } => out(ctx.block_on(dp.find_identity(query))?),
        IdentityCmd::Register {
            reg,
            invitation_id,
            existing_identity,
            faucet_key,
            faucet_proof_file,
            from_shielded,
        } => {
            let funding = match (invitation_id, existing_identity, faucet_key) {
                _ if from_shielded => RegistrationFunding::Shielded { denomination: 0 },
                (Some(link_id), _, _) => RegistrationFunding::Invitation {
                    link_id,
                    request_inviter: true,
                },
                (_, Some(identity), _) => RegistrationFunding::ExistingIdentity { identity },
                (_, _, Some(key)) => {
                    let path = faucet_proof_file.expect("clap requires it with --faucet-key");
                    RegistrationFunding::FaucetAssetLock {
                        key,
                        proof: read_text(&path)?,
                    }
                }
                _ => RegistrationFunding::CoreBalance,
            };
            register(ctx, &dp, reg, funding)
        }
        IdentityCmd::Registrations => out(ctx.block_on(dp.registrations())?),
        IdentityCmd::Resume { draft, caps } => {
            let rows = ctx.block_on(dp.registrations())?;
            let row = rows
                .iter()
                .find(|r| r.draft == draft)
                .ok_or_else(|| CliError::invalid(format!("no registration {draft:?}")))?;
            let grant = match row.waiting {
                Some(RegistrationWait::Unlock | RegistrationWait::Authorize) => {
                    Some(ctx.platform_op(&dp, caps.into())?)
                }
                _ => None,
            };
            out(ctx.block_on(dp.resume_registration(draft, grant))?)
        }
        IdentityCmd::Discard { draft } => out(ctx.block_on(dp.discard_registration(draft))?),
        IdentityCmd::FinishAssetLocks { caps } => {
            let grant = ctx.platform_op(&dp, caps.into())?;
            out(ctx.block_on(dp.finish_asset_locks(grant))?)
        }
        IdentityCmd::UnfinishedTransfers => out(ctx.block_on(dp.unfinished_transfers())?),
        IdentityCmd::FinishTransfer { txid, vout, kind } => {
            // As `shielded shield-resume`: the lock's key signs, which a
            // funding budget unlocks; it spends none.
            let grant = ctx.platform_op(
                &dp,
                GrantRequest {
                    max_duffs: 1,
                    max_credits: 0,
                },
            )?;
            out(ctx.block_on(dp.finish_transfer(kind.into(), txid, vout, grant))?)
        }
        IdentityCmd::FaucetKey { caps } => {
            let grant = ctx.platform_op(&dp, caps.into())?;
            out(ctx.block_on(dp.prepare_faucet_lock(grant))?)
        }
        IdentityCmd::TopUp {
            who,
            duffs,
            quote_only,
        } => {
            let identity = who.or_main(&dp)?;
            let quote = ctx.block_on(dp.top_up_quote(identity.clone(), duffs))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            let outcome = ctx.block_on(dp.top_up(identity, duffs, grant))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        IdentityCmd::TopUpFromPlatform {
            who,
            credits,
            all: _,
            quote_only,
        } => {
            let identity = who.or_main(&dp)?;
            let amount = credits.map_or(WithdrawAmount::All, |credits| WithdrawAmount::Credits {
                credits,
            });
            let quote = ctx.block_on(dp.top_up_from_platform_quote(identity.clone(), amount))?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let grant = ctx.platform_op(&dp, quote.grant)?;
            // What Confirm showed, Max included: its credits and its fee input.
            let amount = quoted_amount(amount, quote.credits, quote.grant);
            let fee_input = quote.inputs.first().cloned();
            let outcome =
                ctx.block_on(dp.top_up_from_platform(identity, amount, fee_input, grant))?;
            Ok(json!({"quote": quote, "outcome": outcome}))
        }
        IdentityCmd::TopUpPending => out(ctx.block_on(dp.pending_top_ups())?),
        IdentityCmd::TopUpStuck => out(ctx.block_on(dp.stuck_top_up_fundings())?),
        IdentityCmd::TopUpResume { txid } => {
            // The apply signs with the lock's funding key, which a grant
            // with a funding budget unlocks; it spends none of it.
            let grant = ctx.platform_op(
                &dp,
                GrantRequest {
                    max_duffs: 1,
                    max_credits: 0,
                },
            )?;
            out(ctx.block_on(dp.resume_top_up(txid, grant))?)
        }
        IdentityCmd::TopUpResolve { txid } => out(ctx.block_on(dp.resolve_top_up(txid))?),
        IdentityCmd::Withdraw {
            who,
            to,
            credits,
            all: _,
            quote_only,
        } => {
            #[cfg(debug_assertions)]
            if injected_fault("withdrawn") {
                let session = Arc::clone(ctx.session);
                ONCE_OUT.set(Some(Box::new(move || {
                    let _ = crate::teardown::wait(session.run_on_engine(async {}));
                    eprintln!("dwcli: told");
                })));
                return Ok(json!({"outcome": {}}));
            }
            let identity = who.or_main(&dp)?;
            let amount = credits.map_or(WithdrawAmount::All, |credits| WithdrawAmount::Credits {
                credits,
            });
            let quote = ctx.withdraw_quote(&dp, identity.clone(), amount)?;
            if quote_only {
                return Ok(json!({"quote": quote}));
            }
            let to = to.expect("clap requires --to without --quote-only");
            let amount = quoted_amount(amount, quote.credits, quote.grant);
            let payment = PlatformPayment::withdrawal(&identity, &to, amount)?;
            let grant = ctx.platform_payment(&dp, quote.grant, payment)?;
            let (outcome, once_out) =
                (ctx.withdraw(&dp, (identity, to), amount, grant)).map_err(withdraw_error)?;
            let answer = json!({"quote": quote, "outcome": outcome});
            ONCE_OUT.set(Some(once_out));
            Ok(answer)
        }
        IdentityCmd::Withdrawals { who } => {
            let identity = who.or_main(&dp)?;
            out(ctx.block_on(dp.withdrawals(identity))?)
        }
        IdentityCmd::Costs => out(dp.cost_table()?),
    }
}

/// A file's text, trimmed; for public inputs such as a faucet proof.
fn read_text(path: &Path) -> Result<String, CliError> {
    Ok(std::fs::read_to_string(path)?.trim().to_string())
}

fn name_cmd(ctx: &Ctx, cmd: NameCmd) -> Result<Value, CliError> {
    match cmd {
        NameCmd::Check { label } => out(check_username(&label)?),
        NameCmd::Availability { label } => {
            out(ctx.block_on(ctx.dashpay()?.name_availability(label))?)
        }
        NameCmd::Register { who, label } => {
            let dp = ctx.dashpay()?;
            let identity = who.or_main(&dp)?;
            let action = GrantAction::RegisterName {
                label: label.clone(),
            };
            let (request, grant) = action_grant(ctx, &dp, &identity, action)?;
            granted(
                request,
                ctx.block_on(dp.register_name(identity, label, grant))?,
            )
        }
        NameCmd::Contest { who, label } => {
            let dp = ctx.dashpay()?;
            let identity = who.or_main(&dp)?;
            out(ctx.block_on(dp.contest_status(identity, label))?)
        }
        NameCmd::Search { prefix, limit } => {
            out(ctx.block_on(ctx.dashpay()?.search_users(prefix, limit))?)
        }
        NameCmd::Resolve { username } => out(ctx.block_on(ctx.dashpay()?.resolve_user(username))?),
    }
}

/// `grant_request` for `action`, then a `PlatformOp` grant: the request
/// (printed as the result's `grant`) and the grant id.
fn action_grant(
    ctx: &Ctx,
    dp: &DashPay,
    identity: &str,
    action: GrantAction,
) -> Result<(Value, String), CliError> {
    let request = ctx.block_on(dp.grant_request(identity.to_string(), action))?;
    Ok((json!(request), ctx.platform_op(dp, request)?))
}

/// A contact payment's broadcast error with its `outcome` and
/// `prepared_txid`: `not_sent` only when `abandon` succeeds. After a panic
/// the engine is not entered again (the session's health probe comes
/// first): the outcome stays `unknown`.
fn broadcast_failure(mut e: CliError, txid: &str, abandon: impl FnOnce() -> bool) -> CliError {
    let not_sent = !e.is_panic() && abandon();
    e.params["outcome"] = json!(if not_sent { "not_sent" } else { "unknown" });
    e.params["prepared_txid"] = json!(txid);
    e
}

/// `pay-contact`. The engine refuses a locked contact itself
/// (`contact.payment_locked`), so this does not read `payment_lock` first.
/// The grant caps the amount and the estimated fee (only the amount with
/// `--subtract-fee`); a fee grown since is `send.grant_exceeded`.
fn pay_contact(
    ctx: &Ctx,
    dp: &DashPay,
    recipient: ContactRecipient,
    accept: bool,
    cancel: bool,
) -> Result<Value, CliError> {
    let (identity, contact) = (recipient.identity.clone(), recipient.contact.clone());
    let (amount, subtract_fee) = (recipient.amount, recipient.subtract_fee);
    let draft = ctx.session.new_tx_draft(dp.wallet_id())?;
    draft.set_contact_recipient(recipient)?;
    let estimate = ctx.block_on(draft.estimate())?;
    let payment = GrantPurpose::Payment {
        max_duffs: if subtract_fee {
            amount
        } else {
            amount + estimate.fee
        },
        payment: ctx.block_on(draft.terms())?.id,
    };
    if !accept {
        let grant = ctx.grant(dp, payment)?;
        let prepared = ctx.block_on(draft.prepare(grant))?;
        if cancel {
            ctx.block_on(draft.abandon(Arc::clone(&prepared)))?;
            return Ok(cancelled(prepared.summary()));
        }
        return match ctx.block_on(draft.broadcast(Arc::clone(&prepared))) {
            Ok(outcome) => Ok(paid(Value::Null, &prepared, &outcome.txid)),
            Err(e) => Err(broadcast_failure(
                CliError::from(e),
                &prepared.summary().txid,
                || ctx.block_on(draft.abandon(Arc::clone(&prepared))).is_ok(),
            )),
        };
    }
    // "Accept and pay" (DP3-01 D14): one credential for both grants, one
    // lease; the payment's `prepare` refuses until the accept established
    // the contact.
    let request = ctx.block_on(dp.grant_request(identity.clone(), GrantAction::AcceptRequest))?;
    let platform = GrantPurpose::PlatformOp {
        max_duffs: request.max_duffs,
        max_credits: request.max_credits,
    };
    let grants = ctx.session.vault().authorize_set(
        &[platform, payment],
        Some(&dp.wallet_id().0),
        credential(ctx.session, ctx.passphrase),
    )?;
    let grants = grants.into_iter().map(|g| g.id).collect();
    let lease =
        ctx.block_on(
            ctx.session
                .begin_flow(dp.wallet_id(), FlowKind::AcceptAndPay, grants, None),
        )?;
    let result = ctx
        .block_on(dp.accept_request(identity, contact, lease.clone()))
        .map_err(CliError::from)
        .map(|_| {
            let payment = (|| {
                let prepared =
                    (ctx.block_on(draft.prepare(lease.clone()))).map_err(PaymentFailed::Prepare)?;
                let outcome = (ctx.block_on(draft.broadcast(Arc::clone(&prepared))))
                    .map_err(PaymentFailed::Broadcast)?;
                Ok(paid(json!(request), &prepared, &outcome.txid))
            })();
            after_accept(json!(request), payment)
        });
    // The lease's last owner: it ends with the payment's hand-off done.
    let _ = ctx.session.end_flow(lease);
    result
}

/// The step of "Accept and pay"'s payment that failed.
enum PaymentFailed {
    Prepare(EngineError),
    Broadcast(EngineError),
}

/// "Accept and pay"'s result once the accept went through (D15): the
/// payment's with `accepted`, or, when the payment failed, a partial
/// success: the contact accepted, the payment's error and what to do next.
/// Not an error: the accept stands, and `--accept` again would be refused.
fn after_accept(grant: Value, payment: Result<Value, PaymentFailed>) -> Value {
    let (e, broadcasting) = match payment {
        Ok(mut paid) => {
            paid["accepted"] = json!(true);
            return paid;
        }
        // Nothing was recorded or sent before the broadcast.
        Err(PaymentFailed::Prepare(e)) => (e, false),
        Err(PaymentFailed::Broadcast(e)) => (e, true),
    };
    let next = if matches!(e, EngineError::Contact(ContactError::PaymentLocked { .. })) {
        // Another payment to the contact, from either step: paying again
        // now would be refused the same way.
        "another payment to the contact (`payment_error.params.txid`) is under way \
         or locked: wait for it, or settle its lock (`contact lock`, \
         `contact resolve-lock`), then pay with `pay-contact` without --accept"
    } else if broadcasting
        && (e.is_task_panic()
            || matches!(e, EngineError::Send(SendFailure::BroadcastUnknown { .. })))
    {
        "the payment may have gone out: the contact is locked until \
         `contact resolve-lock` settles it"
    } else {
        "accepted, payment cancelled: pay now with `pay-contact` without \
         --accept (a new approval)"
    };
    let e = CliError::from(e);
    json!({
        "grant": grant,
        "accepted": true,
        "paid": false,
        "payment_error": {"code": e.code, "message": e.message, "params": e.params},
        "next": next,
    })
}

/// `pay-contact`'s result: the Platform grant it asked for (or null) and
/// the payment.
fn paid(grant: Value, prepared: &PreparedTx, txid: &str) -> Value {
    let s = prepared.summary();
    json!({
        "grant": grant,
        "paid": true,
        "txid": txid,
        "address": recipient_address(s),
        "sent": s.total_sent,
        "fee": s.fee,
        "debit": s.total_debit,
    })
}

/// `pay-contact --cancel`'s result: the payment prepared and abandoned
/// unsent, with what it would have cost; nothing left the wallet.
fn cancelled(s: &PreparedSummary) -> Value {
    json!({
        "grant": Value::Null,
        "paid": false,
        "cancelled": true,
        "prepared_txid": s.txid,
        "address": recipient_address(s),
        "estimated": {"sent": s.total_sent, "fee": s.fee, "debit": s.total_debit},
    })
}

fn recipient_address(s: &PreparedSummary) -> Option<String> {
    (s.outputs.iter())
        .find(|o| !o.is_change)
        .and_then(|o| o.address.clone())
}

/// A write's result: the grant it asked for and the call's outcome.
fn granted<T: Serialize>(grant: Value, outcome: T) -> Result<Value, CliError> {
    Ok(json!({"grant": grant, "outcome": outcome}))
}

fn contact_cmd(ctx: &Ctx, cmd: ContactCmd, stdin: &mut dyn Read) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        ContactCmd::List {
            who,
            sections,
            sort,
            text,
        } => {
            let identity = who.or_main(&dp)?;
            let q = ContactQuery {
                sections,
                sort,
                text,
            };
            out(dp.contacts(identity, q)?)
        }
        ContactCmd::Show { who, contact } => out(dp.contact(who.or_main(&dp)?, contact)?),
        ContactCmd::PendingSetup => out(dp.pending_setup_count()?),
        ContactCmd::Eligibility { who, contact } => {
            out(ctx.block_on(dp.eligibility(who.or_main(&dp)?, contact))?)
        }
        ContactCmd::Request {
            who,
            contact,
            scanned,
            input,
        } => {
            if !scanned && input.input_file.is_some() {
                return Err(CliError::invalid("--input-file needs --scanned"));
            }
            let identity = who.or_main(&dp)?;
            let (to, scan, scanned) = if scanned {
                let text = read_secret(&input, stdin)?;
                let s = ctx.block_on(dp.verify_scanned(text))?;
                let scan = match &s.code {
                    ScannedCode::AutoAcceptClaim { scan, .. } => Some(scan.clone()),
                    ScannedCode::UserLink => None,
                };
                (s.identity.clone(), scan, Some(s))
            } else {
                let to = contact.expect("clap requires a contact without --scanned");
                (to, None, None)
            };
            let (request, grant) = action_grant(ctx, &dp, &identity, GrantAction::SendRequest)?;
            let username = scanned.as_ref().and_then(|s| s.username.clone());
            let outcome = ctx.block_on(dp.send_request(identity, to, scan, username, grant))?;
            Ok(json!({"scanned": scanned, "grant": request, "outcome": outcome}))
        }
        ContactCmd::Scan { input } => {
            let text = read_secret(&input, stdin)?;
            out(ctx.block_on(dp.verify_scanned(text))?)
        }
        ContactCmd::Accept { who, contact } => {
            let identity = who.or_main(&dp)?;
            let (request, grant) = action_grant(ctx, &dp, &identity, GrantAction::AcceptRequest)?;
            granted(
                request,
                ctx.block_on(dp.accept_request(identity, contact, grant))?,
            )
        }
        ContactCmd::Ignore { who, contact } => {
            out(ctx.block_on(dp.ignore(who.or_main(&dp)?, contact))?)
        }
        ContactCmd::Unignore { who, contact } => {
            out(ctx.block_on(dp.unignore(who.or_main(&dp)?, contact))?)
        }
        ContactCmd::Details {
            who,
            contact,
            alias,
            note,
            hidden,
            publish,
        } => {
            let identity = who.or_main(&dp)?;
            let (request, grant) = if publish {
                let action = GrantAction::PublishPrivateDetails;
                let (request, grant) = action_grant(ctx, &dp, &identity, action)?;
                (request, Some(grant))
            } else {
                (Value::Null, None)
            };
            let d = PrivateDetails {
                alias,
                note,
                hidden,
            };
            granted(
                request,
                ctx.block_on(dp.set_private_details(identity, contact, d, grant))?,
            )
        }
        ContactCmd::EnableKeys { who } => {
            let identity = who.or_main(&dp)?;
            let (request, grant) =
                action_grant(ctx, &dp, &identity, GrantAction::EnableDashPayKeys)?;
            granted(
                request,
                ctx.block_on(dp.enable_dashpay_keys(identity, grant))?,
            )
        }
        ContactCmd::Link { who } => out(dp.my_user_link(who.or_main(&dp)?)?),
        ContactCmd::Lock { who, contact } => out(dp.payment_lock(who.or_main(&dp)?, contact)?),
        ContactCmd::ResolveLock { who, contact } => {
            out(ctx.block_on(dp.resolve_payment_lock(who.or_main(&dp)?, contact))?)
        }
        ContactCmd::Activity {
            who,
            contact,
            filter,
            cursor,
        } => out(ctx.block_on(dp.contact_activity(who.or_main(&dp)?, contact, cursor, filter))?),
        ContactCmd::Frequent { who, limit } => out(dp.frequent_contacts(who.or_main(&dp)?, limit)?),
    }
}

fn profile_cmd(ctx: &Ctx, cmd: ProfileCmd) -> Result<Value, CliError> {
    let dp = ctx.dashpay()?;
    match cmd {
        ProfileCmd::Show { who } => out(dp.profile(who.or_main(&dp)?)?),
        ProfileCmd::Limits => out(dp.profile_limits()?),
        ProfileCmd::UploadAvailable => out(dp.avatar_upload_available()?),
        ProfileCmd::Set {
            who,
            display_name,
            public_message,
            avatar_url,
            avatar_file,
            remove_avatar,
            baseline,
            force,
        } => {
            let identity = who.or_main(&dp)?;
            let source = match (avatar_url, avatar_file) {
                (Some(url), _) => Some(AvatarSource::Url { url }),
                (_, Some(path)) => Some(AvatarSource::File {
                    bytes: read_picture(&path)?,
                    crop: None,
                }),
                _ => None,
            };
            let avatar = match source {
                Some(src) => {
                    let candidate = ctx.block_on(dp.prepare_avatar(src))?;
                    if candidate.needs_upload {
                        ctx.block_on(dp.upload_avatar(candidate.id.clone()))?;
                    }
                    AvatarChange::Set {
                        candidate: candidate.id,
                    }
                }
                None if remove_avatar => AvatarChange::Remove,
                None => AvatarChange::Keep,
            };
            // What the edit is made against, read just before it.
            let baseline =
                match (baseline, force) {
                    (_, true) => None,
                    (Some(json), false) => Some(serde_json::from_str(&json).map_err(|e| {
                        CliError::invalid(format!("--baseline is not a profile: {e}"))
                    })?),
                    (None, false) => Some(dp.profile(identity.clone())?),
                };
            let edit = ProfileEdit {
                display_name,
                public_message,
                avatar,
                baseline: baseline.map(|profile| ProfileBaseline { profile }),
            };
            let (request, grant) = action_grant(ctx, &dp, &identity, GrantAction::UpdateProfile)?;
            granted(
                request,
                ctx.block_on(dp.update_profile(identity, edit, grant))?,
            )
        }
        ProfileCmd::PrepareAvatar {
            url,
            file,
            gravatar,
        } => {
            let src = match (url, file, gravatar) {
                (Some(url), _, _) => AvatarSource::Url { url },
                (_, Some(path), _) => AvatarSource::File {
                    bytes: read_picture(&path)?,
                    crop: None,
                },
                (_, _, Some(email)) => AvatarSource::Gravatar { email },
                // clap requires one of the three.
                (None, None, None) => {
                    return Err(CliError::invalid("give --url, --file or --gravatar"));
                }
            };
            out(ctx.block_on(dp.prepare_avatar(src))?)
        }
        ProfileCmd::Pictures { set } => {
            if let Some(on) = set {
                ctx.block_on(ctx.session.set_load_contact_pictures(on == "on"))?;
            }
            out(ctx.session.load_contact_pictures()?)
        }
        ProfileCmd::Avatar { identity, size } => out(ctx.block_on(dp.avatar(identity, size))?),
    }
}

/// `invite create` (DP5-02 T2): a `PlatformOp` grant of the lock and a fee
/// allowance, the engine's test-support maker, and the link to a new 0600
/// file.
#[cfg(feature = "invitation-create-test")]
fn create_invitation(
    ctx: &Ctx,
    duffs: u64,
    username: Option<String>,
    phrase_file: &Path,
    path: &Path,
) -> Result<Value, CliError> {
    use std::os::unix::fs::OpenOptionsExt;
    let dp = ctx.dashpay()?;
    let caps = GrantRequest {
        max_duffs: duffs.saturating_add(100_000),
        max_credits: 0,
    };
    let grant = ctx.platform_op(&dp, caps)?;
    let phrase = Zeroizing::new(std::fs::read(phrase_file)?);
    let phrase = phrase.trim_ascii();
    // Before the lock is funded: a taken path must not lose a funded link.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let link = ctx.block_on(dw_engine::test_support::create_invitation(
        ctx.session,
        dp.wallet_id(),
        grant,
        duffs,
        username,
        phrase,
    ));
    let link = match link {
        Ok(link) => link,
        // A failure after the lock was funded loses its link too; the
        // inviter's seed can still reclaim the voucher (test-only tool).
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(e.into());
        }
    };
    file.write_all(link.as_bytes())?;
    out(json!({"out": path, "duffs": duffs}))
}

fn invite_cmd(ctx: &Ctx, cmd: InviteCmd, stdin: &mut dyn Read) -> Result<Value, CliError> {
    let session = ctx.session;
    match cmd {
        InviteCmd::Claim { reg, input } => {
            let dp = ctx.dashpay()?;
            let link = read_secret(&input, stdin)?;
            let link_id = ctx.block_on(session.stash_invitation(link))?;
            let funding = RegistrationFunding::Invitation {
                link_id: link_id.clone(),
                request_inviter: true,
            };
            // The link stays stashed whatever happens next, so its id is in
            // the error too.
            let mut result = register(ctx, &dp, reg, funding);
            match &mut result {
                Ok(v) => v["link_id"] = link_id.into(),
                Err(e) => e.params["link_id"] = link_id.into(),
            }
            result
        }
        InviteCmd::Stash { input } => {
            let link = read_secret(&input, stdin)?;
            out(ctx.block_on(session.stash_invitation(link))?)
        }
        InviteCmd::Status { link_id } => out(ctx.block_on(session.invitation_status(link_id))?),
        InviteCmd::Pending => out(ctx.block_on(session.pending_invitations())?),
        InviteCmd::Forget { link_id } => out(ctx.block_on(session.forget_invitation(link_id))?),
        #[cfg(feature = "invitation-create-test")]
        InviteCmd::Create {
            duffs,
            username,
            phrase_file,
            out: path,
        } => create_invitation(ctx, duffs, username, &phrase_file, &path),
    }
}

#[cfg(test)]
#[path = "dashpay_heap_tests.rs"]
mod heap_tests;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use clap::{CommandFactory, Parser};
    use dw_engine::platform::{DashPayStatus, Eligibility, UsernameRule};
    use dw_engine::{
        DashNetwork, EngineConfig, EngineEvent, EventSink, PreparedOutput, SessionOptions,
    };
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};

    use super::*;
    use crate::{Cli, Command};

    /// What came of an earlier withdrawal is an error of its own, which says how to go
    /// on; any other says nothing of it. No option goes past one.
    #[test]
    fn an_earlier_withdrawal_says_how_to_go_on() {
        let artifact = || String::from("a");
        let hint = "dwcli dashpay session";
        for e in [
            CreditsError::WithdrawalLanded {
                artifact: artifact(),
            },
            CreditsError::EarlierWithdrawalUnknown,
            CreditsError::EarlierUnknown,
        ] {
            let (code, text) = (e.code(), e.to_string());
            let e = withdraw_error(e);
            assert_eq!(e.code, code);
            assert!(e.message.starts_with(&text) && e.message.contains(hint));
        }
        for e in [
            CreditsError::MovePending { id: artifact() },
            PlatformError::BroadcastUnknown {
                artifact: artifact(),
            }
            .into(),
        ] {
            let text = e.to_string();
            assert_eq!(withdraw_error(e).message, text);
        }
    }

    #[test]
    fn held_four_input_move_uses_the_quoted_principal() {
        let credits = 40_000_000_000;
        let quote = MoveToCoreQuote {
            credits,
            fee_credits: 2_000_000,
            withdrawal_credits: 39_990_000_000,
            expected_duffs: 39_989_810,
            to: "receive".into(),
            grant: GrantRequest {
                max_duffs: 0,
                max_credits: credits,
            },
            exit_of: Some("held-payment".into()),
        };
        assert_eq!(
            quoted_move_amount(&quote, WithdrawAmount::All),
            WithdrawAmount::Credits {
                credits: 39_990_000_000
            }
        );
        let unheld = MoveToCoreQuote {
            exit_of: None,
            ..quote
        };
        assert_eq!(
            quoted_move_amount(&unheld, WithdrawAmount::All),
            WithdrawAmount::QuotedAll {
                credits: 39_990_000_000,
                max_credits: credits,
            }
        );
        let some = WithdrawAmount::Credits { credits: 7 };
        assert_eq!(quoted_move_amount(&unheld, some), some);
    }

    /// DEC-1058 #4: what Shielded is still syncing rides in the params.
    #[test]
    fn a_not_synced_refusal_names_what_it_waits_for() {
        use dw_engine::platform::ShieldedSyncWait;
        let e = ShieldedError::NotSynced {
            reason: ShieldedSyncWait::Journal,
        };
        assert_eq!(shielded_params(&e), json!({"reason": "journal"}));
    }

    #[test]
    fn each_send_failure_has_its_own_code() {
        let code = |f: SendFailure| CliError::from(EngineError::Send(f)).code;
        assert_eq!(code(SendFailure::NoPeers), "send.no_peers");
        assert_eq!(
            code(SendFailure::BroadcastRejected {
                reason: "bad-txns".into()
            }),
            "send.broadcast_rejected"
        );
        assert_eq!(
            code(SendFailure::BroadcastUnknown {
                reason: "no verdict".into()
            }),
            "send.broadcast_unknown"
        );
        assert_eq!(code(SendFailure::Cancelled), "send.cancelled");
        assert_eq!(code(SendFailure::TxTooLarge), "send.tx_too_large");
        assert_eq!(
            code(SendFailure::GrantExceeded {
                max_duffs: 1,
                outflow: 2
            }),
            "send.grant_exceeded"
        );
    }

    /// D15 (Sol r1): an accept that went through and a payment that did
    /// not is a partial success, never a plain error.
    #[test]
    fn accept_and_pay_reports_an_accepted_contact_whose_payment_failed() {
        let grant = json!({"max_duffs": 1});
        let cancelled = EngineError::Send(SendFailure::Cancelled);
        let message = cancelled.to_string();
        let r = after_accept(grant.clone(), Err(PaymentFailed::Broadcast(cancelled)));
        assert_eq!(r["accepted"], json!(true));
        assert_eq!(r["paid"], json!(false));
        assert_eq!(r["grant"], grant);
        assert_eq!(r["payment_error"]["code"], json!("send.cancelled"));
        assert_eq!(r["payment_error"]["message"], json!(message));
        assert!(r["next"].as_str().unwrap().contains("without --accept"));

        let unknown = EngineError::Send(SendFailure::BroadcastUnknown {
            reason: "no verdict".into(),
        });
        let r = after_accept(grant.clone(), Err(PaymentFailed::Broadcast(unknown)));
        assert_eq!(r["payment_error"]["code"], json!("send.broadcast_unknown"));
        assert_eq!(r["paid"], json!(false));
        assert!(r["next"].as_str().unwrap().contains("resolve-lock"));

        // A panic in `prepare` sent nothing: pay again.
        let panicked = EngineError::Internal(dw_engine::TASK_PANICKED.into());
        let r = after_accept(grant.clone(), Err(PaymentFailed::Prepare(panicked)));
        assert!(r["next"].as_str().unwrap().contains("without --accept"));
        let panicked = EngineError::Internal(dw_engine::TASK_PANICKED.into());
        let r = after_accept(grant.clone(), Err(PaymentFailed::Broadcast(panicked)));
        assert!(r["next"].as_str().unwrap().contains("resolve-lock"));

        // Sol r2: another payment locks the contact, found at either step.
        for failed in [PaymentFailed::Prepare, PaymentFailed::Broadcast] {
            let locked = EngineError::Contact(ContactError::PaymentLocked { txid: "t0".into() });
            let r = after_accept(grant.clone(), Err(failed(locked)));
            assert_eq!(r["paid"], json!(false));
            assert_eq!(r["payment_error"]["code"], json!("contact.payment_locked"));
            assert_eq!(r["payment_error"]["params"]["txid"], json!("t0"));
            let next = r["next"].as_str().unwrap();
            assert!(next.contains("resolve-lock"), "{next}");
            assert!(!next.contains("pay now"), "{next}");
        }

        let r = after_accept(grant, Ok(json!({"txid": "t"})));
        assert_eq!(r, json!({"txid": "t", "accepted": true}));
    }

    const GROUPS: &[&str] = &[
        "dashpay",
        "identity",
        "name",
        "contact",
        "pay-contact",
        "profile",
        "invite",
        "platform-addr",
        "shielded",
    ];

    /// The rows whose calls have real bodies (DP1-05, DP1-03, E0-04, DP2-01,
    /// DP2-03, DP1-02, DP2-02, DP1-06, DP3-01, DP4-01, DP6-01, DP5-02, 0.1 E1), with the
    /// line each prints on the tests' wallet, which has no identity and no
    /// Platform.
    const IMPLEMENTED: &[(&str, &str)] = &[
        // Release 0.1 (lane E2): the Platform addresses.
        (
            "platform-addr status",
            r#"{"ok":true,"result":{"credits":0,"movable_credits":0,"duffs":0,"addresses":[],"synced_at":null,"syncing":false,"sends_active":true,"sends_off":null}}"#,
        ),
        ("platform-addr activity", r#"{"ok":true,"result":[]}"#),
        ("platform-addr incoming", r#"{"ok":true,"result":[]}"#),
        // Offline (DAPI refuses): the pass and the plan's proved read.
        ("platform-addr sync", UNAVAILABLE),
        (
            "platform-addr move-to-core --credits 5 --quote-only",
            UNAVAILABLE,
        ),
        // A new wallet, offline: SPV has not caught up (BL-153).
        (
            "dashpay status",
            r#"{"ok":true,"result":{"kind":"no_identity","reason":"waiting_for_sync"}}"#,
        ),
        ("dashpay events", NO_IDENTITY),
        ("dashpay events --identity I --cursor 3", NOT_BASE58),
        ("dashpay unread --identity I", NOT_BASE58),
        ("dashpay mark-read --identity I 7", NOT_BASE58),
        ("identity list", r#"{"ok":true,"result":[]}"#),
        ("identity show", NO_IDENTITY),
        ("identity set-main I", NO_IDENTITY),
        ("identity discover", NO_PLATFORM),
        ("identity show --identity I", NOT_IDENTIFIER),
        ("identity refresh --identity I", NOT_IDENTIFIER),
        ("identity refresh", NO_IDENTITY),
        ("identity refresh --all", r#"{"ok":true,"result":[]}"#),
        ("identity find alice", NO_PLATFORM),
        ("pay-contact C --amount 1", NO_IDENTITY),
        (
            "pay-contact --identity I C --amount 1000 --note hi",
            NOT_BASE58,
        ),
        (
            "pay-contact --identity I C --amount 1000 --accept",
            NOT_BASE58,
        ),
        ("name check alice", ALICE),
        ("name availability alice", NO_PLATFORM),
        ("name register --identity I bob", NO_PLATFORM),
        ("name contest --identity I alice", NOT_IDENTIFIER),
        ("dashpay sync-status", SYNC_STATUS),
        ("dashpay leases", r#"{"ok":true,"result":[]}"#),
        ("identity register --label alice", NO_PLATFORM),
        (
            "identity register --label alice --invitation-id L --quote-only",
            NO_PLATFORM,
        ),
        (
            "identity register --label alice --existing-identity I",
            NO_PLATFORM,
        ),
        ("identity registrations", r#"{"ok":true,"result":[]}"#),
        (
            "identity resume D --max-duffs 1 --max-credits 2",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"no registration \"D\"","params":{"detail":"no registration \"D\""}}}"#,
        ),
        (
            "identity discard D",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: unknown draft","params":{"detail":"unknown draft"}}}"#,
        ),
        (
            "identity finish-asset-locks --max-credits 50000",
            r#"{"ok":true,"result":{"resumed":0,"completed":0,"still_pending":0,"already_used":0,"by_kind":[],"unread":[]}}"#,
        ),
        (
            "identity faucet-key",
            r#"{"ok":false,"error":{"code":"platform.feature_off","message":"feature off: faucet","params":{"feature":"faucet"}}}"#,
        ),
        (
            "identity unfinished-transfers",
            r#"{"ok":true,"result":{"locks":[],"complete":false,"unread":[],"checking":false}}"#,
        ),
        (
            "identity finish-transfer ab12",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: txid is not a hex txid","params":{"detail":"txid is not a hex txid"}}}"#,
        ),
        (
            "dashpay dispatch-status ab12",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: not a txid, transition hash or step id","params":{"detail":"not a txid, transition hash or step id"}}}"#,
        ),
        (
            "contact list --identity I --section requests --sort username",
            NOT_BASE58,
        ),
        ("contact show --identity I C", NOT_BASE58),
        ("contact pending-setup", r#"{"ok":true,"result":0}"#),
        ("name search al --limit 5", NO_PLATFORM),
        ("name resolve alice.dash", NO_PLATFORM),
        ("contact link --identity I", NOT_BASE58),
        ("contact request --identity I --scanned", NOT_A_CODE),
        ("contact scan", NOT_A_CODE),
        ("contact eligibility --identity I C", NOT_BASE58),
        ("contact request --identity I C", NOT_BASE58),
        ("contact accept --identity I C", NOT_BASE58),
        ("contact ignore --identity I C", NOT_BASE58),
        ("contact unignore --identity I C", NOT_BASE58),
        ("contact enable-keys --identity I", NOT_BASE58),
        (
            "contact details --identity I C --alias Al --hidden",
            NOT_BASE58,
        ),
        ("contact details --identity I C --publish", NOT_BASE58),
        // DP3-01.
        ("contact lock --identity I C", NOT_BASE58),
        ("contact resolve-lock --identity I C", NOT_BASE58),
        // DP3-02.
        ("contact activity --identity I C --filter sent", NOT_BASE58),
        ("contact frequent --identity I", NOT_BASE58),
        // DP4-01.
        ("profile show --identity I", NOT_BASE58),
        (
            "profile limits",
            r#"{"ok":true,"result":{"display_name_max":25,"public_message_max":140}}"#,
        ),
        ("profile set --identity I --display-name Al", NOT_BASE58),
        // DP4-02: a private address is refused before any connection.
        (
            "identity register --label alice --avatar-url https://10.0.0.1/a.png",
            FETCH_FAILED,
        ),
        ("profile upload-available", r#"{"ok":true,"result":false}"#),
        (
            "profile set --identity I --avatar-url https://10.0.0.1/a.png",
            FETCH_FAILED,
        ),
        ("profile avatar I --size large", NOT_BASE58),
        (
            "profile prepare-avatar --url https://10.0.0.1/a.png",
            FETCH_FAILED,
        ),
        ("profile prepare-avatar --file /nonexistent/a.png", NO_FILE),
        (
            "profile pictures --set off",
            r#"{"ok":true,"result":false}"#,
        ),
        ("identity balance --identity I", NOT_IDENTIFIER),
        (
            "identity top-up --identity I --duffs 100000",
            NOT_IDENTIFIER,
        ),
        ("identity top-up-pending", r#"{"ok":true,"result":[]}"#),
        (
            "identity withdraw --identity I --credits 5 --to yA",
            NOT_IDENTIFIER,
        ),
        (
            "identity withdraw --identity I --all --quote-only",
            NOT_IDENTIFIER,
        ),
        ("identity withdrawals --identity I", NOT_IDENTIFIER),
        (
            "identity top-up-from-platform --identity I --credits 5 --quote-only",
            NOT_IDENTIFIER,
        ),
        ("identity top-up-stuck", r#"{"ok":true,"result":[]}"#),
        (
            "identity top-up-resume abababababababababababababababababababababababababababababababab",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: no top-up lock has that txid","params":{"detail":"no top-up lock has that txid"}}}"#,
        ),
        (
            "identity top-up-resolve abababababababababababababababababababababababababababababababab",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: no pending top-up of that txid is proved","params":{"detail":"no pending top-up of that txid is proved"}}}"#,
        ),
        ("identity costs", COSTS),
        // DP5-01: stdin is empty, no invitation link.
        ("invite claim --label alice", INVITATION_INVALID),
        ("invite stash", INVITATION_INVALID),
        ("invite pending", r#"{"ok":true,"result":[]}"#),
        ("invite forget L", NOT_STASHED),
        // DP5-02.
        ("invite status L", NOT_STASHED),
        // DP5-02 T2, debug builds with its feature only: the phrase file is
        // read before anything is funded.
        #[cfg(feature = "invitation-create-test")]
        (
            "invite create --duffs 100000 --phrase-file /nonexistent/p --out /nonexistent/l",
            NO_FILE,
        ),
        // 0.1 E1: regtest's floor (13) is past the activation; the new
        // wallet's account binds from the vault, and is not ready: no pass
        // has scanned it this session (Platform is not started here).
        // With no hold, the status omits last_pass_failure_reason.
        (
            "shielded status",
            r#"{"ok":true,"result":{"active":true,"protocol_version":14,"activation_version":12,"ready":false,"balance":0,"unseen":0,"pending":0,"pending_shields":[],"unresolved_spends":[],"held_spends":[],"held":0,"unrecorded_spends":[],"synced_index":null,"last_sync_at":null,"syncing":false,"prover_ready":false,"spends_available":false,"account":"bound","scan":null,"last_pass_failed":false}}"#,
        ),
        ("shielded sync", NO_PLATFORM),
        // This build cannot spend from Shielded: no receive address is
        // issued and no way into or out of the pool is quoted.
        ("shielded address", NO_PLATFORM),
        ("shielded fundraising", NO_PLATFORM),
        ("shielded address --new", NO_PLATFORM),
        ("shielded shield --duffs 100000", NO_PLATFORM),
        (
            "shielded shield-resume ab12",
            r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: txid is not a hex txid","params":{"detail":"txid is not a hex txid"}}}"#,
        ),
        ("shielded send --to tZ --credits 5 --memo hi", NO_PLATFORM),
        ("shielded unshield --credits 5 --to yA", NO_PLATFORM),
        (
            "shielded unshield-to-platform --credits 5 --to yA",
            NO_PLATFORM,
        ),
        ("shielded move --to core --credits 5", NO_PLATFORM),
        (
            "shielded history --offset 1 --limit 5",
            r#"{"ok":true,"result":[]}"#,
        ),
    ];

    const NOT_STASHED: &str = r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: not a stashed link id","params":{"detail":"not a stashed link id"}}}"#;

    const INVITATION_INVALID: &str = r#"{"ok":false,"error":{"code":"invitation.invalid","message":"invitation invalid","params":{}}}"#;

    /// `I` is not an identity id, as the credits and identity calls word it.
    const NOT_IDENTIFIER: &str = r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: identity is not a base58 identifier","params":{"detail":"identity is not a base58 identifier"}}}"#;

    /// The cost table at the SDK's seed protocol version (14, the floor
    /// `dash_sdk::sdk::min_protocol_version` sets on every network), priced at
    /// its fee version.
    const COSTS: &str = r#"{"ok":true,"result":{"protocol_version":14,"contact_request":139638280,"profile_update":228255720,"contact_info":230453000,"enable_dashpay_keys":98301600,"credits_per_duff":1000,"top_up_fee":50500000,"top_up_min_duffs":1000000,"platform_top_up_reserve":60424880,"low_credits":2282557200,"empty_credits":228255720}}"#;

    /// `SECRET`'s `dapk` is not Base58; the error does not quote it.
    const NOT_A_CODE: &str = r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: not a DashPay contact code","params":{"detail":"not a DashPay contact code"}}}"#;

    /// A fresh wallet before `start_spv`: nothing ran, and quorum keys come
    /// from SPV only (strict mode, E0-10b).
    const SYNC_STATUS: &str = r#"{"ok":true,"result":{"startup":"not_run","last_pass":null,"pending_contact_crypto":0,"contacts_paused":false,"loops":[{"sync_loop":"identity_sync","running":false,"last_run_at":null,"next_run_at":null},{"sync_loop":"dash_pay_sync","running":false,"last_run_at":null,"next_run_at":null},{"sync_loop":"dpns_sync","running":false,"last_run_at":null,"next_run_at":null},{"sync_loop":"platform_address_sync","running":false,"last_run_at":null,"next_run_at":null}],"quorum_source":"spv","platform_enabled":true,"addresses":"pending"}}"#;

    /// `I` and `C` are not identity ids.
    const NOT_BASE58: &str = r#"{"ok":false,"error":{"code":"invalid_argument","message":"invalid argument: not a Base58 identity id","params":{"detail":"not a Base58 identity id"}}}"#;

    const NO_IDENTITY: &str = r#"{"ok":false,"error":{"code":"identity.not_found","message":"identity: identity not found","params":{}}}"#;

    const NO_PLATFORM: &str = r#"{"ok":false,"error":{"code":"platform.unavailable","message":"platform unavailable","params":{}}}"#;
    /// A missing `--file`, in the platform's words.
    #[cfg(not(windows))]
    const NO_FILE: &str = r#"{"ok":false,"error":{"code":"io","message":"io error: No such file or directory (os error 2)","params":{}}}"#;
    #[cfg(windows)]
    const NO_FILE: &str = r#"{"ok":false,"error":{"code":"io","message":"io error: The system cannot find the path specified. (os error 3)","params":{}}}"#;
    /// `platform.unavailable`: an offline read.
    const UNAVAILABLE: &str = r#"{"ok":false,"error":{"code":"platform.unavailable","message":"platform unavailable","params":{}}}"#;
    /// `avatar.fetch_failed` (DP4-02).
    const FETCH_FAILED: &str = r#"{"ok":false,"error":{"code":"avatar.fetch_failed","message":"avatar fetch failed","params":{}}}"#;

    /// `name check alice`: valid, normalized and contested (DPNS rules).
    const ALICE: &str = r#"{"ok":true,"result":{"valid":true,"normalized":"a11ce","contested":true,"rules":[{"rule":"min_length","passed":true},{"rule":"max_length","passed":true},{"rule":"allowed_characters","passed":true},{"rule":"no_edge_hyphen","passed":true},{"rule":"no_double_hyphen","passed":true}]}}"#;

    /// What tests feed a command that reads a bearer input.
    const SECRET: &[u8] = b"  dash:?du=alice&dapk=SECRET-MATERIAL\n";

    /// Every DashPay command but `dashpay session` with the facade call it
    /// reaches first while the bodies are stubs. A write asks for its grant
    /// first, so its first call is its quote or `grant_request`. A DP task
    /// that fills in a body moves its rows on to the next stub, or gives
    /// the row its line in [`IMPLEMENTED`].
    const TABLE: &[(&str, &str)] = &[
        ("platform-addr status", "DashPay.platform_addresses"),
        ("platform-addr activity", "DashPay.platform_activity"),
        ("platform-addr incoming", "DashPay.incoming_transfers"),
        ("platform-addr sync", "DashPay.sync_platform_addresses"),
        (
            "platform-addr move-to-core --credits 5 --quote-only",
            "DashPay.move_to_core_quote",
        ),
        ("dashpay status", "DashPay.status"),
        ("dashpay sync", "DashPay.sync_now"),
        ("dashpay sync-status", "DashPay.sync_status"),
        ("dashpay leases", "NetworkSession.leases"),
        ("dashpay dispatch-status ab12", "DashPay.dispatch_status"),
        ("dashpay events --identity I --cursor 3", "DashPay.events"),
        ("dashpay events", "DashPay.identities"),
        ("dashpay unread --identity I", "DashPay.unread_count"),
        ("dashpay mark-read --identity I 7", "DashPay.mark_read"),
        ("identity list", "DashPay.identities"),
        ("identity show --identity I", "DashPay.identity_detail"),
        ("identity show", "DashPay.identities"),
        ("identity set-main I", "DashPay.set_main_identity"),
        ("identity balance --identity I", "DashPay.refresh_balance"),
        ("identity discover", "DashPay.discover_identities"),
        ("identity refresh --identity I", "DashPay.refresh_identity"),
        ("identity refresh", "DashPay.identities"),
        ("identity refresh --all", "DashPay.refresh_identities"),
        ("identity find alice", "DashPay.find_identity"),
        (
            "identity register --label alice",
            "DashPay.registration_quote",
        ),
        (
            "identity register --label alice --avatar-url https://10.0.0.1/a.png",
            "DashPay.prepare_avatar",
        ),
        (
            "identity register --label alice --invitation-id L --quote-only",
            "DashPay.registration_quote",
        ),
        (
            "identity register --label alice --existing-identity I",
            "DashPay.registration_quote",
        ),
        ("identity registrations", "DashPay.registrations"),
        (
            "identity resume D --max-duffs 1 --max-credits 2",
            "DashPay.registrations",
        ),
        ("identity discard D", "DashPay.discard_registration"),
        (
            "identity finish-asset-locks --max-credits 50000",
            "DashPay.finish_asset_locks",
        ),
        ("identity faucet-key", "DashPay.prepare_faucet_lock"),
        (
            "identity unfinished-transfers",
            "DashPay.unfinished_transfers",
        ),
        ("identity finish-transfer ab12", "DashPay.finish_transfer"),
        (
            "identity top-up --identity I --duffs 100000",
            "DashPay.top_up_quote",
        ),
        (
            "identity withdraw --identity I --credits 5 --to yA",
            "DashPay.withdraw_quote",
        ),
        (
            "identity withdraw --identity I --all --quote-only",
            "DashPay.withdraw_quote",
        ),
        ("identity costs", "DashPay.cost_table"),
        ("identity withdrawals --identity I", "DashPay.withdrawals"),
        (
            "identity top-up-from-platform --identity I --credits 5 --quote-only",
            "DashPay.top_up_from_platform_quote",
        ),
        ("identity top-up-pending", "DashPay.pending_top_ups"),
        ("identity top-up-stuck", "DashPay.stuck_top_up_fundings"),
        (
            "identity top-up-resume abababababababababababababababababababababababababababababababab",
            "DashPay.resume_top_up",
        ),
        (
            "identity top-up-resolve abababababababababababababababababababababababababababababababab",
            "DashPay.resolve_top_up",
        ),
        ("name check alice", "check_username"),
        ("name availability alice", "DashPay.name_availability"),
        ("name register --identity I bob", "DashPay.grant_request"),
        ("name contest --identity I alice", "DashPay.contest_status"),
        ("name search al --limit 5", "DashPay.search_users"),
        ("name resolve alice.dash", "DashPay.resolve_user"),
        (
            "contact list --identity I --section requests --sort username",
            "DashPay.contacts",
        ),
        ("contact show --identity I C", "DashPay.contact"),
        ("contact pending-setup", "DashPay.pending_setup_count"),
        ("contact eligibility --identity I C", "DashPay.eligibility"),
        ("contact request --identity I C", "DashPay.send_request"),
        (
            "contact request --identity I --scanned",
            "DashPay.verify_scanned",
        ),
        ("contact scan", "DashPay.verify_scanned"),
        ("contact accept --identity I C", "DashPay.accept_request"),
        ("contact ignore --identity I C", "DashPay.ignore"),
        ("contact unignore --identity I C", "DashPay.unignore"),
        (
            "contact details --identity I C --alias Al --hidden",
            "DashPay.set_private_details",
        ),
        (
            "contact details --identity I C --publish",
            "DashPay.set_private_details",
        ),
        (
            "contact enable-keys --identity I",
            "DashPay.enable_dashpay_keys",
        ),
        ("contact link --identity I", "DashPay.my_user_link"),
        ("contact lock --identity I C", "DashPay.payment_lock"),
        (
            "contact resolve-lock --identity I C",
            "DashPay.resolve_payment_lock",
        ),
        (
            "contact activity --identity I C --filter sent",
            "DashPay.contact_activity",
        ),
        ("contact frequent --identity I", "DashPay.frequent_contacts"),
        (
            "pay-contact --identity I C --amount 1000 --note hi",
            "TxDraft.set_contact_recipient",
        ),
        (
            "pay-contact --identity I C --amount 1000 --accept",
            "TxDraft.set_contact_recipient",
        ),
        ("pay-contact C --amount 1", "DashPay.identities"),
        ("profile show --identity I", "DashPay.profile"),
        ("profile limits", "DashPay.profile_limits"),
        (
            "profile upload-available",
            "DashPay.avatar_upload_available",
        ),
        (
            "profile set --identity I --display-name Al",
            "DashPay.update_profile",
        ),
        (
            "profile set --identity I --avatar-url https://10.0.0.1/a.png",
            "DashPay.prepare_avatar",
        ),
        ("profile avatar I --size large", "DashPay.avatar"),
        (
            "profile prepare-avatar --url https://10.0.0.1/a.png",
            "DashPay.prepare_avatar",
        ),
        (
            "profile prepare-avatar --file /nonexistent/a.png",
            "DashPay.prepare_avatar",
        ),
        (
            "profile pictures --set off",
            "NetworkSession.set_load_contact_pictures",
        ),
        (
            "invite claim --label alice",
            "NetworkSession.stash_invitation",
        ),
        ("invite stash", "NetworkSession.stash_invitation"),
        ("invite status L", "NetworkSession.invitation_status"),
        ("invite pending", "NetworkSession.pending_invitations"),
        ("invite forget L", "NetworkSession.forget_invitation"),
        #[cfg(feature = "invitation-create-test")]
        (
            "invite create --duffs 100000 --phrase-file /nonexistent/p --out /nonexistent/l",
            "DashPay.grant_request",
        ),
        ("shielded status", "DashPay.shielded_status"),
        ("shielded sync", "DashPay.shielded_sync"),
        ("shielded address", "DashPay.shielded_receive_address"),
        ("shielded fundraising", "DashPay.shielded_fundraising"),
        ("shielded address --new", "DashPay.shielded_new_address"),
        ("shielded shield --duffs 100000", "DashPay.shield_quote"),
        ("shielded shield-resume ab12", "DashPay.resume_shield"),
        (
            "shielded send --to tZ --credits 5 --memo hi",
            "DashPay.shielded_send_quote",
        ),
        (
            "shielded unshield --credits 5 --to yA",
            "DashPay.unshield_quote",
        ),
        (
            "shielded unshield-to-platform --credits 5 --to yA",
            "DashPay.unshield_to_platform_quote",
        ),
        (
            "shielded move --to core --credits 5",
            "DashPay.shielded_move_quote",
        ),
        (
            "shielded history --offset 1 --limit 5",
            "DashPay.shielded_history",
        ),
    ];

    /// Parses a command line (no argument holds a space).
    fn parse(line: &str) -> Result<DashPayCommand, clap::Error> {
        let argv = ["dwcli", "--datadir", "/nonexistent"]
            .into_iter()
            .chain(line.split_whitespace());
        match Cli::try_parse_from(argv)?.command {
            Command::DashPay(cmd) => Ok(cmd),
            _ => panic!("{line:?} is not a DashPay command"),
        }
    }

    /// The command a table row names: `group sub`, or the group alone.
    fn path(line: &str) -> String {
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            ["pay-contact", ..] => "pay-contact".into(),
            [group, sub, ..] => format!("{group} {sub}"),
            ref other => panic!("bad row {other:?}"),
        }
    }

    /// Parses and runs a command line, with [`SECRET`] on stdin.
    fn run(engine: &Engine, session: &Arc<NetworkSession>, line: &str) -> Result<Value, CliError> {
        let cmd = parse(line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
        let base = Ctx {
            engine,
            session,
            passphrase: None,
            wallet: None,
        };
        exec(&base, cmd, &mut &SECRET[..], &mut std::io::sink())
    }

    /// `shielded fundraising` fails when its sync pass reports a failure,
    /// rather than answering `received_notes: null` with `ok: true`.
    #[test]
    fn a_failed_fundraising_sync_fails_the_command() {
        let status = |failed: bool, reason: Option<&str>| -> ShieldedStatus {
            serde_json::from_value(json!({
                "active": true, "protocol_version": 14, "activation_version": 12, "ready": false,
                "balance": 0, "unseen": 0, "pending": 0, "pending_shields": [], "unresolved_spends": [],
                "held_spends": [], "held": 0, "unrecorded_spends": [], "synced_index": null,
                "last_sync_at": null, "syncing": false, "prover_ready": false,
                "spends_available": false, "account": "bound", "scan": null,
                "last_pass_failed": failed, "last_pass_failure_reason": reason,
            }))
            .unwrap()
        };
        assert!(super::synced(&status(false, None)).is_ok());
        let failed = super::synced(&status(true, None)).unwrap_err();
        assert_eq!(failed.code, "shielded.sync_failed");
        assert_eq!(failed.params, json!({ "reason": null }));
        let held = super::synced(&status(true, Some("history_import"))).unwrap_err();
        assert_eq!(held.params, json!({ "reason": "history_import" }));
    }

    #[test]
    fn the_table_covers_every_dashpay_command() {
        let cli = Cli::command();
        let mut want = BTreeSet::new();
        for group in GROUPS {
            let g = cli.find_subcommand(group).expect(group);
            let subs: Vec<_> = g
                .get_subcommands()
                .map(|s| s.get_name())
                .filter(|n| *n != "help")
                .collect();
            if subs.is_empty() {
                want.insert(group.to_string());
            }
            want.extend(subs.into_iter().map(|s| format!("{group} {s}")));
        }
        // Tested on its own below.
        assert!(want.remove("dashpay session"));
        // The smoke's funding: debug builds with its feature only, no test.
        if cfg!(feature = "platform-addr-fund") {
            assert!(want.remove("platform-addr fund"));
        }
        let have: BTreeSet<_> = TABLE.iter().map(|(args, _)| path(args)).collect();
        assert_eq!(have, want);
    }

    /// Identity ids for the table's `I` and `C`.
    const ID1: &str = "29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2";
    const ID2: &str = "3JF3sEqM796hk5WFqA6EtmEwJQ9quALszsfJyvXNQKy3";

    /// Every table row, with real ids for its placeholders, is admitted by
    /// a session's grammar and parsed by clap.
    #[test]
    fn every_command_passes_the_session_grammar() {
        let hex = "ab".repeat(32);
        for (line, _) in TABLE {
            let args: Vec<Zeroizing<String>> = line
                .split_whitespace()
                .map(|t| match t {
                    "I" => ID1,
                    "C" => ID2,
                    "L" | "D" => "d1",
                    "yA" => "yTw4tvqFpDXagzVgq6v2WShbBBUYoMnCXp",
                    "tZ" => "tdash1zqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
                    "ab12" => &hex,
                    t => t,
                })
                .map(|t| Zeroizing::new(t.to_string()))
                .collect();
            assert_eq!(grammar::check(&args), Ok(()), "{line:?}");
            let parsed = RequestArgs::try_parse_from(args.iter().map(|a| a.as_str()));
            assert!(parsed.is_ok(), "{line:?}");
        }
    }

    #[test]
    fn a_cancelled_payment_reports_nothing_paid() {
        let output = |address: &str, is_change| PreparedOutput {
            address: Some(address.into()),
            amount: 7,
            is_change,
            is_mine: is_change,
            label: None,
        };
        let s = PreparedSummary {
            txid: "t1".into(),
            fee: 3,
            fee_rate_per_kb: 1000,
            size_bytes: 200,
            inputs: vec![],
            outputs: vec![output("change", true), output("contact", false)],
            total_sent: 7,
            external_sent: 7,
            total_debit: 10,
            waits_for_incoming: false,
            spends_fully_mixed: false,
        };
        let r = cancelled(&s);
        assert_eq!(
            r,
            json!({
                "grant": null,
                "paid": false,
                "cancelled": true,
                "prepared_txid": "t1",
                "address": "contact",
                "estimated": {"sent": 7, "fee": 3, "debit": 10},
            })
        );
        for key in ["txid", "sent", "debit"] {
            assert!(r.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_send_failure_names_its_kind_and_reason() {
        let rejected = CliError::from(EngineError::Send(SendFailure::BroadcastRejected {
            reason: "bad-txns-inputs-missingorspent".into(),
        }));
        assert_eq!(
            rejected.params,
            json!({"kind": "broadcast_rejected", "reason": "bad-txns-inputs-missingorspent"})
        );
        let no_peers = CliError::from(EngineError::Send(SendFailure::NoPeers));
        assert_eq!(no_peers.params, json!({"kind": "no_peers"}));
        let spent = CliError::from(EngineError::Send(SendFailure::PreparedTxSpent));
        assert_eq!(spent.params, json!({"kind": "prepared_tx_spent"}));
    }

    #[test]
    fn a_broadcast_panic_stays_unknown_without_entering_the_engine() {
        let e = broadcast_failure(panic_error("an engine task", "the call"), "t1", || {
            panic!("abandon after a panic")
        });
        assert!(e.is_panic());
        assert_eq!(e.params["outcome"], "unknown");
        assert_eq!(e.params["prepared_txid"], "t1");
        let no_peers = || CliError::from(EngineError::Send(SendFailure::NoPeers));
        let e = broadcast_failure(no_peers(), "t2", || true);
        assert_eq!(
            (
                e.params["outcome"].as_str(),
                e.params["prepared_txid"].as_str()
            ),
            (Some("not_sent"), Some("t2"))
        );
        let e = broadcast_failure(no_peers(), "t3", || false);
        assert_eq!(e.params["outcome"], "unknown");
    }

    #[test]
    fn pay_contact_cancel_is_a_flag_apart_from_accept() {
        let line = format!("pay-contact {ID1} --amount 5 --cancel");
        let Ok(DashPayCommand::PayContact { cancel, accept, .. }) = parse(&line) else {
            panic!("{line:?}");
        };
        assert!(cancel && !accept);
        let both = format!("pay-contact {ID1} --amount 5 --cancel --accept");
        assert!(parse(&both).is_err(), "{both:?}");
    }

    #[test]
    fn global_options_parse_on_either_side_of_the_subcommand() {
        let w = "00".repeat(32);
        for args in [
            format!("identity --wallet {w} --spv list"),
            format!("identity list --wallet {w} --spv"),
        ] {
            let Ok(DashPayCommand::Identity { common, .. }) = parse(&args) else {
                panic!("{args:?}");
            };
            assert_eq!(common.wallet.as_deref(), Some(w.as_str()));
            assert!(common.spv);
        }
    }

    #[test]
    fn bad_arguments_are_refused_by_the_parser() {
        for args in [
            // Bearer inputs never come from argv.
            "invite claim --label a dash:?invite",
            "invite stash dash:?invite",
            "contact scan dash:?du=a&dapk=b",
            "identity register",
            "identity register --label a --invitation-id L --existing-identity I",
            "identity register --label a --faucet-key K",
            "identity register --label a --faucet-proof-file /p",
            "identity top-up",
            "identity withdraw --to yA",
            "identity withdraw --credits 5 --all --to yA",
            "identity withdraw --credits 5",
            "identity set-main",
            "identity refresh --identity I --all",
            "identity find",
            "name check",
            "contact request",
            "contact request C --scanned",
            "dashpay session extra",
            "contact list --sort bogus",
            "contact list --section everyone",
            "contact activity C --filter both",
            "profile set --avatar-url u --remove-avatar",
            "profile set --baseline null --force",
            "profile avatar I --size huge",
            "profile prepare-avatar",
            "profile prepare-avatar --url https://x/a.png --gravatar a@b.de",
            "profile pictures --set maybe",
            "pay-contact C",
            "pay-contact C --amount -1",
            "dashpay mark-read",
        ] {
            assert!(parse(args).is_err(), "{args:?} parsed");
        }
    }

    #[test]
    fn profile_get_is_profile_show() {
        let Ok(DashPayCommand::Profile {
            cmd: ProfileCmd::Show { who },
            ..
        }) = parse("profile get --identity I")
        else {
            panic!();
        };
        assert_eq!(who.identity.as_deref(), Some("I"));
    }

    #[test]
    fn enum_options_take_the_json_names() {
        let Ok(DashPayCommand::Contact {
            cmd: ContactCmd::List { sections, sort, .. },
            ..
        }) = parse("contact list --section hidden --section pending --sort last_activity")
        else {
            panic!();
        };
        assert_eq!(sections, [ContactSection::Hidden, ContactSection::Pending]);
        assert_eq!(sort, ContactSort::LastActivity);
    }

    struct NullSink;

    impl EventSink for NullSink {
        fn emit(&self, _event: EngineEvent) {}
    }

    fn engine(root: &Path) -> Engine {
        Engine::new(
            EngineConfig {
                data_root: root.to_path_buf(),
                worker_threads: Some(2),
                vault: VaultConfig {
                    kdf: KdfPolicy::Fixed(KdfParams::TEST),
                    os_store: Arc::new(MemoryOsStore::new()),
                    ..VaultConfig::default()
                },
            },
            Arc::new(NullSink),
        )
        .unwrap()
    }

    /// An open regtest session with no DAPI behind it.
    fn open(engine: &Engine) -> Arc<NetworkSession> {
        let opts = SessionOptions {
            dapi_addresses: vec!["http://127.0.0.1:1".into()],
            ..Default::default()
        };
        engine
            .block_on(engine.open_network(DashNetwork::Regtest, opts))
            .unwrap()
    }

    /// [`open`] with an unencrypted vault (its key in memory) and one
    /// wallet.
    fn session(root: &Path) -> (Engine, Arc<NetworkSession>) {
        let engine = engine(root);
        let session = open(&engine);
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        engine.block_on(session.create_wallet(12)).unwrap();
        (engine, session)
    }

    /// Output that fails: every write once `fail_after` lines are written,
    /// or (with `fail_flush`) the flush after that many lines.
    struct FailWriter {
        lines: usize,
        fail_after: usize,
        fail_flush: bool,
        written: Vec<u8>,
    }

    impl Write for FailWriter {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if !self.fail_flush && self.lines >= self.fail_after {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.lines += b.iter().filter(|c| **c == b'\n').count();
            self.written.extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.fail_flush && self.lines > self.fail_after {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        }
    }

    const WITHDRAW: &str = concat!(
        r#"{"args":["identity","withdraw","--credits","1000000000","--identity","#,
        r#""8eTDkBhpQjHeqgbVeriwLeZr1tCa6yBGw76SckvD1cwc","--to","#,
        r#""yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf"]}"#,
        "\n"
    );

    fn withdrawn() -> WithdrawOutcome {
        WithdrawOutcome {
            credits: 1_000_000_000,
            expected_duffs: None,
            remaining_credits: None,
            withdrawal: "b".into(),
        }
    }

    /// The engine is told of a withdrawal's answer once its line is written and flushed,
    /// for each one, and never where that failed. Mutants: tell it before; tell it
    /// whatever came of the line.
    #[test]
    fn a_withdrawal_is_told_once_its_line_is_out() {
        use std::sync::Mutex;
        let _exclusive = crate::teardown::exclusive();
        #[derive(Default)]
        struct Log {
            steps: Vec<&'static str>,
            fails: Option<&'static str>,
        }
        struct Out(Arc<Mutex<Log>>);
        impl Out {
            fn step(&self, step: &'static str) -> std::io::Result<()> {
                let mut log = self.0.lock().unwrap();
                if log.fails == Some(step) {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                if log.steps.last() != Some(&step) {
                    log.steps.push(step);
                }
                Ok(())
            }
        }
        impl Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.step("write").map(|()| b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.step("flush")
            }
        }
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: Some("11".repeat(32)),
        };
        for fails in [None, Some("write"), Some("flush")] {
            let log = Arc::new(Mutex::new(Log {
                fails,
                ..Default::default()
            }));
            let told = Arc::clone(&log);
            TEST_WITHDRAW.set(Some(Box::new(move || {
                let told = Arc::clone(&told);
                let once_out: OnceOut = Box::new(move || told.lock().unwrap().steps.push("told"));
                Ok((withdrawn(), once_out))
            })));
            let requests = WITHDRAW.repeat(10);
            let end = session_loop(&ctx, &mut requests.as_bytes(), &mut Out(Arc::clone(&log)));
            TEST_WITHDRAW.set(None);
            assert_eq!(end.is_ok(), fails.is_none());
            let steps = log.lock().unwrap().steps.clone();
            match fails {
                None => assert_eq!(steps, ["write", "flush", "told"].repeat(10)),
                Some(_) => assert!(!steps.contains(&"told"), "{steps:?}"),
            }
            assert!(!reports_early());
        }
    }

    /// A session whose engine could not be told of an answer in time ends there: that
    /// answer stands, and no request after it is read. Mutant: go on.
    #[test]
    fn a_session_ends_where_the_engine_was_not_told_in_time() {
        let _exclusive = crate::teardown::exclusive();
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: Some("11".repeat(32)),
        };
        let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = Arc::clone(&asked);
        TEST_WITHDRAW.set(Some(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let missed: OnceOut = Box::new(|| crate::teardown::abandon("missed"));
            Ok((withdrawn(), missed))
        })));
        let mut out = Vec::new();
        let requests = WITHDRAW.repeat(3);
        let end = session_loop(&ctx, &mut requests.as_bytes(), &mut out);
        TEST_WITHDRAW.set(None);
        assert_eq!(end.unwrap_err().code, "session_poisoned");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(out.contains(r#""ok":true"#), "{out}");
    }

    /// The one withdrawal of a command is told the same way, and only as what it was
    /// answered: not where the command panicked after it. Mutant: tell it whatever the
    /// answer says.
    #[test]
    fn a_commands_withdrawal_is_told_by_its_own_answer() {
        let _exclusive = crate::teardown::exclusive();
        let broken = || Err(std::io::ErrorKind::BrokenPipe.into());
        for (result, written, tells) in [
            (Ok(json!({})), Ok(()), true),
            (Ok(json!({})), broken(), false),
            (Err(panic_error("dwcli", "the command")), Ok(()), false),
        ] {
            let told = Arc::new(AtomicBool::new(false));
            let tell = Arc::clone(&told);
            ONCE_OUT.set(Some(Box::new(move || tell.store(true, Ordering::SeqCst))));
            assert!(reports_early());
            super::told(&result, &written);
            assert_eq!(told.load(Ordering::SeqCst), tells);
            assert!(!reports_early());
        }
    }

    /// In a session an earlier withdrawal is told with its own code, and nothing is
    /// sent; that answer is out before the same request, given again, is read, and
    /// makes one withdrawal. The next session is told again. Each request asks the engine
    /// once. Mutant: ask it again within the request.
    #[test]
    fn a_session_tells_an_earlier_withdrawal_before_it_goes_on() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;
        struct Out(Rc<RefCell<Vec<u8>>>);
        impl Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.borrow_mut().write(b)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: Some("11".repeat(32)),
        };
        let sent = Rc::new(Cell::new(0));
        // The engine tells each start of it once (`dw-engine`,
        // `an_earlier_one_is_told_until_a_later_one_is_stored`).
        let run = |requests: usize| {
            let out = Rc::new(RefCell::new(Vec::new()));
            let (seen, count) = (Rc::clone(&out), Rc::clone(&sent));
            let mut told = false;
            TEST_WITHDRAW.set(Some(Box::new(move || {
                if !std::mem::replace(&mut told, true) {
                    return Err(CreditsError::WithdrawalLanded {
                        artifact: "a".into(),
                    });
                }
                let seen = String::from_utf8(seen.borrow().clone()).unwrap();
                assert!(seen.contains("credits.withdrawal_landed"), "{seen}");
                count.set(count.get() + 1);
                Ok((withdrawn(), Box::new(|| ())))
            })));
            let requests = WITHDRAW.repeat(requests);
            session_loop(&ctx, &mut requests.as_bytes(), &mut Out(Rc::clone(&out))).unwrap();
            TEST_WITHDRAW.set(None);
            let out = String::from_utf8(out.borrow().clone()).unwrap();
            assert!(!out.contains("invalid_argument"), "{out}");
            let told = |line: &str| line.contains("credits.withdrawal_landed");
            (out.lines().map(told).collect::<Vec<_>>(), sent.get())
        };
        assert_eq!(run(1), (vec![true], 0));
        assert_eq!(run(1), (vec![true], 0));
        assert_eq!(run(2), (vec![true, false], 1));
    }

    /// Sol r3 finding 1: a failed probe ends the session poisoned whatever
    /// its output does. Each envelope's write and each flush fails in turn,
    /// and the result still tells `main` to skip the engine's shutdown.
    #[test]
    fn a_failed_probe_survives_output_errors() {
        let _exclusive = crate::teardown::exclusive();
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: None,
        };
        let requests = concat!(
            r#"{"args":["dashpay","status"],"id":1}"#,
            "\n",
            r#"{"args":["name","check","alice"],"id":2}"#,
            "\n"
        );
        TEST_FAULT.set(Some("task-panic-poison"));
        for fail_flush in [false, true] {
            for fail_after in [0, 1] {
                let mut output = FailWriter {
                    lines: 0,
                    fail_after,
                    fail_flush,
                    written: Vec::new(),
                };
                let result = session_loop(&ctx, &mut requests.as_bytes(), &mut output);
                write_abandoned(&mut output, &result);
                let case = format!("fail_after {fail_after}, fail_flush {fail_flush}");
                assert_eq!(
                    result.as_ref().unwrap_err().code,
                    "session_poisoned",
                    "{case}"
                );
                assert!(crate::teardown::abandoned().is_some(), "{case}");
                // Both envelopes were attempted, and request 2 never ran.
                let written = String::from_utf8(output.written).unwrap();
                let expected = match (fail_flush, fail_after) {
                    (false, 0) => 0,
                    (false, _) => 1,
                    (true, _) => 2,
                };
                assert_eq!(written.lines().count(), expected, "{case}: {written}");
                if expected == 2 {
                    assert!(written.contains(r#""id":1}"#), "{case}: {written}");
                    assert!(written.contains("session_poisoned"), "{case}: {written}");
                }
                assert!(!written.contains(r#""id":2"#), "{case}: {written}");
            }
        }
        TEST_FAULT.set(None);
    }

    /// Runs `line` with `passphrase`, then the teardown `main` runs after
    /// it, and checks that the engine is abandoned after its health probe
    /// failed, within `bound`. Returns the command's result.
    fn assert_abandoned(
        engine: Engine,
        session: Arc<NetworkSession>,
        passphrase: Option<&Zeroizing<Vec<u8>>>,
        line: &str,
        bound: Duration,
    ) -> Result<Value, CliError> {
        let cmd = parse(line).unwrap();
        abandoned_after(engine, session, bound, |engine, session| {
            super::run(engine, session, passphrase, cmd)
        })
    }

    /// [`assert_abandoned`] for any `command`.
    fn abandoned_after(
        engine: Engine,
        session: Arc<NetworkSession>,
        bound: Duration,
        command: impl FnOnce(&Engine, &Arc<NetworkSession>) -> Result<Value, CliError>,
    ) -> Result<Value, CliError> {
        let _exclusive = crate::teardown::exclusive();
        let start = std::time::Instant::now();
        let result = command(&engine, &session);
        let teardown = crate::teardown::shut_down(engine, &session, false);
        let elapsed = start.elapsed();
        let why = teardown.expect_err("the engine was shut down");
        assert!(why.contains("health probe"), "{why}");
        assert!(elapsed < bound, "{elapsed:?}");
        result
    }

    /// A sink that, once armed, wedges the engine and panics on the next
    /// event `when` picks, in the engine task that emits it (Sol r4's and
    /// r5's sketch). The engine has two workers. One task parks whichever
    /// is free, however long it takes to come free; a second is queued for
    /// the other, which is the emitting one until its task has unwound.
    /// `wedged` is set once both are, just before the panic.
    struct WedgeOn {
        when: fn(&EngineEvent) -> bool,
        armed: AtomicBool,
        wedged: AtomicBool,
        session: std::sync::Mutex<Option<Arc<NetworkSession>>>,
    }

    const WEDGE_WAIT: Duration = Duration::from_secs(30);

    impl EventSink for WedgeOn {
        fn emit(&self, event: EngineEvent) {
            if (self.when)(&event) && self.armed.swap(false, Ordering::SeqCst) {
                let session = self.session.lock().unwrap().clone().unwrap();
                let free = park_engine_task(&session).unwrap();
                free.started
                    .recv_timeout(WEDGE_WAIT)
                    .expect("no worker came free to be parked");
                let other = park_engine_task(&session).unwrap();
                other
                    .queued
                    .recv_timeout(WEDGE_WAIT)
                    .expect("the second parked task was never queued");
                self.wedged.store(true, Ordering::SeqCst);
                panic!("injected event callback panic");
            }
        }
    }

    /// A session's stdin that ends once its [`WedgeOn`] has wedged the
    /// engine and the panic has marked it poisoned, so the teardown after
    /// the session cannot run before.
    struct EndsOnceWedged(Arc<WedgeOn>);

    impl Read for EndsOnceWedged {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            self.fill_buf().map(<[u8]>::len)
        }
    }

    impl BufRead for EndsOnceWedged {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            let start = std::time::Instant::now();
            while !(self.0.wedged.load(Ordering::SeqCst) && dw_engine::engine_poisoned()) {
                assert!(
                    start.elapsed() < WEDGE_WAIT * 2,
                    "the engine was never wedged"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(&[])
        }

        fn consume(&mut self, _: usize) {}
    }

    /// An open regtest session whose sink is a [`WedgeOn`], not armed yet.
    fn wedge_on(
        root: &Path,
        kdf: KdfParams,
        when: fn(&EngineEvent) -> bool,
    ) -> (Engine, Arc<NetworkSession>, Arc<WedgeOn>) {
        let sink = Arc::new(WedgeOn {
            when,
            armed: AtomicBool::new(false),
            wedged: AtomicBool::new(false),
            session: std::sync::Mutex::new(None),
        });
        let engine = Engine::new(
            EngineConfig {
                data_root: root.to_path_buf(),
                worker_threads: Some(2),
                vault: VaultConfig {
                    kdf: KdfPolicy::Fixed(kdf),
                    os_store: Arc::new(MemoryOsStore::new()),
                    ..VaultConfig::default()
                },
            },
            Arc::clone(&sink) as Arc<dyn EventSink>,
        )
        .unwrap();
        let session = open(&engine);
        *sink.session.lock().unwrap() = Some(Arc::clone(&session));
        (engine, session, sink)
    }

    /// Sol r4 finding 1: a task panic in the unlock before the command is
    /// probed like the command's own, and a failed probe abandons the
    /// engine instead of shutting it down.
    #[test]
    fn an_unlock_task_panic_abandons_a_failed_engine() {
        let dir = dw_testutil::private_tempdir();
        // An encrypted vault: dwcli builds no test KDF.
        let (engine, session, sink) = wedge_on(dir.path(), KdfParams::FLOOR, |e| {
            matches!(e, EngineEvent::VaultLockState { .. })
        });
        let passphrase = Zeroizing::new(b"r4 unlock passphrase".to_vec());
        let create = passphrase.clone();
        engine
            .block_on(session.vault_op(move |v| v.create(Some(&create[..]))))
            .unwrap();
        session.lock_vault_sync().unwrap();
        sink.armed.store(true, Ordering::SeqCst);
        let result = assert_abandoned(
            engine,
            session,
            Some(&passphrase),
            "dashpay status",
            crate::teardown::PROBE_TIMEOUT * 3,
        );
        assert!(result.is_err_and(|e| e.is_panic()));
    }

    /// Sol r5 finding 1: the task that actually starts SPV panics (its
    /// `start_spv` call has returned) as it announces SPV running, so
    /// `--spv` goes on to the command. The panic marked the engine
    /// poisoned: it fails its probe before SPV is stopped or the engine is
    /// shut down. `spv_state` reads `Running` before the event is sent, so
    /// the command is a session whose stdin ends only once the engine is
    /// wedged and poisoned: a one-shot command could reach the SPV stop
    /// first (#252).
    #[test]
    fn a_panic_in_the_spv_start_task_abandons_a_failed_engine() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session, sink) = wedge_on(dir.path(), KdfParams::FLOOR, |e| {
            matches!(e, EngineEvent::SpvStateChanged { running: true, .. })
        });
        sink.armed.store(true, Ordering::SeqCst);
        let mut stdin = EndsOnceWedged(sink);
        let cmd = parse("dashpay session --spv").unwrap();
        let bound = crate::teardown::PROBE_TIMEOUT * 3;
        let result = abandoned_after(engine, session, bound, |engine, session| {
            let ctx = Ctx {
                engine,
                session,
                passphrase: None,
                wallet: None,
            };
            exec(&ctx, cmd, &mut stdin, &mut std::io::sink())
        });
        assert_eq!(result.unwrap(), json!({"requests": 0}));
    }

    /// Sol r5 finding 2: the SPV stop's task panics after an ordinary
    /// command error. The command's result stands, and the engine fails its
    /// probe before its shutdown.
    #[test]
    fn a_panic_in_the_spv_stop_task_abandons_a_failed_engine() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session, sink) = wedge_on(dir.path(), KdfParams::FLOOR, |e| {
            matches!(e, EngineEvent::SpvStateChanged { running: false, .. })
        });
        crate::pay::ensure_spv_running(&engine, &session, Duration::from_secs(60)).unwrap();
        sink.armed.store(true, Ordering::SeqCst);
        let result = assert_abandoned(
            engine,
            session,
            None,
            "dashpay status --spv",
            crate::teardown::PROBE_TIMEOUT * 3,
        );
        assert!(
            !sink.armed.load(Ordering::SeqCst),
            "the stop task never ran"
        );
        assert_eq!(result.unwrap_err().code, "wallet_not_found");
    }

    /// DEC-110's deadline: on an engine that stalls with no panic at all,
    /// the SPV stop and the shutdown end within their bounds and the engine
    /// is abandoned. In its own process (`dashpay_r5`) no panic marks the
    /// engine poisoned and the deadline ends it; here another test's panic
    /// may have, and the probe may end it first.
    #[test]
    fn a_stalled_engine_is_abandoned_within_the_deadline() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        let _exclusive = crate::teardown::exclusive();
        wedge_engine(&session);
        let start = std::time::Instant::now();
        let stop = crate::teardown::stop_spv(&session, false);
        let teardown = crate::teardown::shut_down(engine, &session, false);
        let elapsed = start.elapsed();
        assert!(stop.is_err(), "{stop:?}");
        let why = teardown.expect_err("the engine was shut down");
        assert!(
            why.contains("deadline") || why.contains("health probe"),
            "{why}"
        );
        let bound = crate::teardown::DEFAULT_DEADLINE + crate::teardown::PROBE_TIMEOUT;
        assert!(elapsed < bound + Duration::from_secs(5), "{elapsed:?}");
    }

    /// Sol r4 finding 1, `--spv`: a task panic while SPV starts keeps its
    /// classification across the start helper, so it is probed too.
    #[test]
    fn an_spv_start_task_panic_abandons_a_failed_engine() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(dir.path());
        TEST_FAULT.set(Some("spv-task-panic-wedge"));
        let result = assert_abandoned(
            engine,
            session,
            None,
            "dashpay status --spv",
            crate::teardown::PROBE_TIMEOUT * 3,
        );
        TEST_FAULT.set(None);
        assert!(result.is_err_and(|e| e.is_panic()));
    }

    #[test]
    fn every_command_reports_its_stub_as_a_json_error() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        for (row, _) in IMPLEMENTED {
            assert!(TABLE.iter().any(|(args, _)| args == row), "{row:?}");
        }
        for (args, call) in TABLE {
            let mut line = envelope(&run(&engine, &session, args));
            // Whether the prover is built by now depends on the machine (CI
            // runners finish it before this row); only its type is checked.
            let result = line.get_mut("result");
            if let Some(ready) = result.and_then(|r| r.get_mut("prover_ready")) {
                assert!(ready.is_boolean(), "{line}");
                *ready = json!(false);
            }
            assert!(!line.to_string().contains("SECRET"), "{args:?}");
            if let Some((_, want)) = IMPLEMENTED.iter().find(|(row, _)| row == args) {
                let want: Value = serde_json::from_str(want).unwrap();
                assert_eq!(line, want, "{args:?}");
                continue;
            }
            assert_eq!(
                line,
                json!({
                    "ok": false,
                    "error": {
                        "code": "platform.not_implemented",
                        "message": format!("not implemented: {call}"),
                        "params": {"call": call},
                    },
                }),
                "{args:?}"
            );
        }
        engine.block_on(engine.shutdown()).unwrap();
    }

    /// `/dev/zero` as a picture: read only to one byte over the cap, which
    /// the engine refuses as `avatar.too_large`.
    #[cfg(unix)]
    #[test]
    fn a_picture_file_is_read_only_past_the_cap() {
        let bytes = read_picture(Path::new("/dev/zero")).unwrap();
        assert_eq!(bytes.len(), (5 << 20) + 1);
    }

    #[test]
    fn the_wallet_option_is_checked() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        let w = "ab".repeat(32);
        let err = run(&engine, &session, "dashpay status --wallet nothex").unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        // An unknown id still gets a handle; the call checks the wallet
        // (m4 §0).
        let err = run(&engine, &session, &format!("dashpay status --wallet {w}")).unwrap_err();
        assert_eq!(err.code, "wallet_not_found");
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn no_wallet_is_the_engine_code() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine(&dir.path().join("data"));
        let session = open(&engine);
        let err = run(&engine, &session, "identity list").unwrap_err();
        assert_eq!(err.code, "wallet_not_found");
        // `name check` and the invitation calls need no wallet.
        let alice: Value = serde_json::from_str(ALICE).unwrap();
        assert_eq!(
            run(&engine, &session, "name check alice").unwrap(),
            alice["result"]
        );
        let err = run(&engine, &session, &crate::test_stub::STUB_ARGS.join(" ")).unwrap_err();
        assert_eq!(err.code, crate::test_stub::STUB_CODE);
        assert_eq!(err.params, json!({"detail": crate::test_stub::STUB_DETAIL}));
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn results_are_the_records_serde_form() {
        let status = DashPayStatus::Ready { main: "Id1".into() };
        assert_eq!(
            envelope(&out(status)),
            json!({"ok": true, "result": {"kind": "ready", "main": "Id1"}})
        );
        assert_eq!(envelope(&out(())), json!({"ok": true, "result": null}));
        assert_eq!(
            envelope(&out(Option::<u64>::None)),
            json!({"ok": true, "result": null})
        );
    }

    fn error_json(e: impl Into<CliError>) -> Value {
        envelope(&Err(e.into()))["error"].clone()
    }

    #[test]
    fn errors_carry_their_code_and_parameters() {
        assert_eq!(
            error_json(PlatformError::InsufficientCredits {
                needed: 5,
                available: 2
            }),
            json!({
                "code": "platform.insufficient_credits",
                "message": "insufficient credits: 5 needed, 2 available",
                "params": {"needed": 5, "available": 2},
            })
        );
        assert_eq!(
            error_json(PlatformError::GrantExceeded {
                purpose: dw_engine::platform::BudgetPurpose::Credits,
                needed: 9,
                remaining: 1,
            })["params"],
            json!({"purpose": "credits", "needed": 9, "remaining": 1})
        );
        assert_eq!(
            error_json(PlatformError::Identity(IdentityError::KeysMissing {
                purpose: dw_engine::platform::KeyPurpose::Encryption,
            })),
            json!({
                "code": "identity.keys_missing",
                "message": "identity: identity has no Encryption key",
                "params": {"purpose": "encryption"},
            })
        );
        let e = error_json(ContactError::Ineligible {
            reason: Eligibility::NoDashPayKeys,
        });
        assert_eq!(e["code"], "contact.ineligible");
        assert_eq!(e["params"], json!({"reason": "no_dash_pay_keys"}));
        // A wrapped domain reports the inner code and parameters.
        let e = error_json(RegistrationError::from(NameError::Invalid {
            rules: vec![UsernameRule::MinLength, UsernameRule::NoEdgeHyphen],
        }));
        assert_eq!(e["code"], "name.invalid");
        assert_eq!(
            e["params"],
            json!({"rules": ["min_length", "no_edge_hyphen"]})
        );
        let e = error_json(CreditsError::Platform(PlatformError::WillBeSent {
            artifact: "topup/1/funding".into(),
        }));
        assert_eq!(e["code"], "platform.will_be_sent");
        assert_eq!(e["params"], json!({"artifact": "topup/1/funding"}));
        let e = error_json(CreditsError::BelowMinimum {
            min: 100,
            max: None,
        });
        assert_eq!(
            (e["code"].clone(), e["params"].clone()),
            (json!("credits.below_minimum"), json!({"min": 100}))
        );
        // Vault and engine errors keep their own m1 codes.
        assert_eq!(
            error_json(EngineError::Vault(VaultError::NoVault))["code"],
            "vault.no_vault"
        );
        assert_eq!(
            error_json(EngineError::WalletNotFound("x".into()))["code"],
            "wallet_not_found"
        );
    }

    #[test]
    fn bearer_inputs_are_trimmed_and_never_quoted() {
        let none = SecretInput { input_file: None };
        let s = read_secret(&none, &mut &SECRET[..]).unwrap();
        assert_eq!(s.expose(), "dash:?du=alice&dapk=SECRET-MATERIAL");
        let err = read_secret(&none, &mut &b" \n\t"[..]).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = read_secret(&none, &mut &b"\xffSECRET"[..]).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        assert!(!err.message.contains("SECRET"), "{}", err.message);

        let dir = dw_testutil::private_tempdir();
        let file = dir.path().join("link");
        std::fs::write(&file, SECRET).unwrap();
        let from_file = SecretInput {
            input_file: Some(file),
        };
        let s = read_secret(&from_file, &mut &b"ignored"[..]).unwrap();
        assert_eq!(s.expose(), "dash:?du=alice&dapk=SECRET-MATERIAL");
        let missing = SecretInput {
            input_file: Some(dir.path().join("missing")),
        };
        assert_eq!(read_secret(&missing, &mut &[][..]).unwrap_err().code, "io");
    }

    #[test]
    fn a_session_runs_one_command_per_line() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        let mut requests = Vec::new();
        for line in [
            &br#"{"args":["dashpay","status"],"id":1}"#[..],
            b"",
            br#"{"args":["invite","stash"],"input":"dash:?invite=SECRET-MATERIAL","id":"b"}"#,
            br#"{"args":["contact","request","C"],"input":"x"} "dash:?SECRET-MATERIAL""#,
            br#"{"args":["invite","stash","dash:?invite=SECRET-MATERIAL"],"id":3}"#,
            br#"{"argz":["dashpay","status"],"input":"SECRET-MATERIAL","id":4}"#,
            b"\xff\xfeSECRET-MATERIAL",
            &[b'S'; MAX_LINE + 10],
            br#"{"args":["dashpay","session"]}"#,
            br#"{"args":["identity","list","--spv"]}"#,
            br#"{"args":["teleport"]}"#,
            br#"{"args":["dashpay","sync"],"id":5}"#,
        ] {
            requests.extend_from_slice(line);
            requests.push(b'\n');
        }
        let base = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: None,
        };
        let cmd = parse("dashpay session").unwrap();
        let mut answers = Vec::new();
        let done = exec(&base, cmd, &mut &requests[..], &mut answers).unwrap();
        assert_eq!(done, json!({"requests": 11}));
        let answers = String::from_utf8(answers).unwrap();
        assert!(!answers.contains("SECRET"), "{answers}");
        let lines: Vec<Value> = answers
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 11);
        let call = |i: usize| lines[i]["error"]["params"]["call"].clone();
        assert_eq!(
            (lines[0]["id"].clone(), lines[0]["result"]["kind"].clone()),
            (json!(1), json!("no_identity"))
        );
        // Not an invitation link (DP5-01): refused, quoting nothing.
        assert_eq!(
            (lines[1]["id"].clone(), lines[1]["error"]["code"].clone()),
            (json!("b"), json!("invitation.invalid"))
        );
        // Every refusal is answered in turn and the session goes on.
        let ids = [None, Some(3), Some(4), None, None, None, None, None];
        for (i, id) in (2..10).zip(ids) {
            assert_eq!(
                lines[i]["error"]["code"], "invalid_argument",
                "{}",
                lines[i]
            );
            assert_eq!(
                lines[i].get("id"),
                id.map(Value::from).as_ref(),
                "{}",
                lines[i]
            );
        }
        assert_eq!(
            (lines[10]["id"].clone(), call(10)),
            (json!(5), json!("DashPay.sync_now"))
        );
        engine.block_on(engine.shutdown()).unwrap();
    }

    /// Review DW-E0-09 r2 finding 4: the probe fails on an error, not only
    /// on a panic. A closed session answers `network_not_open`.
    #[test]
    fn the_health_probe_fails_closed() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: None,
        };
        assert!(crate::teardown::healthy(ctx.session, false));
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        );
        assert!(session.wallet_infos().is_err());
        assert!(!crate::teardown::healthy(ctx.session, false));
        engine.block_on(engine.shutdown()).unwrap();
    }

    /// Review DW-E0-09 r2 finding 3: an engine task's panic is a panic
    /// error (outcome unknown, health probed) that quotes nothing, through
    /// the engine's error and through a facade error's `detail`.
    #[test]
    fn engine_task_panics_are_panics() {
        let dir = dw_testutil::private_tempdir();
        let engine = engine(&dir.path().join("data"));
        let session = open(&engine);
        let e: CliError = engine
            .block_on(session.run_on_engine::<(), _>(async {
                panic!("task panic carrying dashpay://invite?pk=PANIC-SECRET")
            }))
            .unwrap_err()
            .into();
        assert!(e.is_panic());
        let line = envelope(&Err(e));
        assert_eq!(line["error"]["code"], "internal");
        assert_eq!(
            line["error"]["params"]["detail"],
            "an engine task panicked; the call's outcome is unknown"
        );
        assert!(!line.to_string().contains("PANIC-SECRET"), "{line}");
        let facade: CliError = PlatformError::Internal {
            detail: TASK_PANICKED.into(),
        }
        .into();
        assert!(facade.is_panic());
        let other: CliError = PlatformError::Internal { detail: "x".into() }.into();
        assert!(!other.is_panic());
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn grants_come_from_the_vault() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        let ctx = Ctx {
            engine: &engine,
            session: &session,
            passphrase: None,
            wallet: None,
        };
        let dp = ctx.dashpay().unwrap();
        let caps = GrantRequest {
            max_duffs: 100_000,
            max_credits: 1_000_000,
        };
        assert!(!ctx.platform_op(&dp, caps).unwrap().is_empty());
        assert!(!ctx.identity_scan(&dp).unwrap().is_empty());
        engine.block_on(engine.shutdown()).unwrap();

        // Without a vault there is no grant, and the command's JSON line
        // carries the vault's code.
        let dir = dw_testutil::private_tempdir();
        let engine = self::engine(&dir.path().join("data"));
        let session = open(&engine);
        let w = "ab".repeat(32);
        let err = run(
            &engine,
            &session,
            &format!("identity discover --wallet {w}"),
        )
        .unwrap_err();
        assert_eq!(err.code, "vault.no_vault");
        engine.block_on(engine.shutdown()).unwrap();
    }

    #[test]
    fn an_input_file_needs_scanned() {
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = session(&dir.path().join("data"));
        let err = run(
            &engine,
            &session,
            "contact request --identity I C --input-file /x",
        )
        .unwrap_err();
        assert_eq!(
            (err.code, err.params),
            (
                "invalid_argument",
                json!({"detail": "--input-file needs --scanned"})
            )
        );
        engine.block_on(engine.shutdown()).unwrap();
    }

    /// The row's rule: the DashPay commands reach Platform through the
    /// facade only. dwcli does not depend on platform-wallet or the SDK,
    /// and this module uses none of dw-engine's non-facade Platform modules.
    #[test]
    fn dwcli_does_not_depend_on_platform_crates() {
        let source = include_str!("dashpay.rs");
        let code = &source[..source.find("#[cfg(test)]").unwrap()];
        for banned in [
            "platform_wallet",
            "dash_sdk",
            "dpp::",
            "signers",
            "keys_policy",
        ] {
            assert!(!code.contains(banned), "dashpay.rs uses {banned}");
        }
        let manifest = include_str!("../Cargo.toml");
        for line in manifest.lines() {
            let name = line.split([' ', '=']).next().unwrap_or_default();
            for banned in [
                "platform-wallet",
                "platform-wallet-storage",
                "dash-sdk",
                "dpp",
            ] {
                assert_ne!(name, banned, "dwcli depends on {banned}");
                assert!(
                    !line.contains(&format!("package = \"{banned}\""))
                        && line.trim() != format!("[dependencies.{banned}]"),
                    "dwcli depends on {banned}"
                );
            }
        }
    }
}
