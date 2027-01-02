//! DashPay and Platform glue over platform-wallet (DASHPAY §3.1). The
//! library owns the protocol; this module supplies what it asks the host
//! for: signers over the vault, bring-up order, read models and flows.
//! [`DashPay`] is the facade the UI binding and `dwcli` call; its records
//! live in the domain files and are re-exported here one by one, so a `pub`
//! helper never becomes API by accident.

mod address_transitions;
pub(crate) mod app_connect;
mod app_connect_net;
mod app_connect_plan;
pub(crate) mod app_sign;
mod app_sign_describe;
mod app_sign_net;
mod app_sign_system;
mod app_sign_tokens;
pub(crate) mod attribution;
mod avatar;
mod avatar_cache;
mod avatar_dhash;
mod avatar_fetch;
mod avatar_image;
#[cfg(test)]
pub(crate) mod avatar_tests;
mod balances;
mod banner;
#[cfg(test)]
mod banner_tests;
mod bringup;
#[cfg(test)]
mod close_unload_gate_tests;
mod coin_choice;
mod contact_addresses;
mod contact_names;
pub(crate) mod contact_payout;
mod contacts;
pub(crate) mod contacts_model;
#[cfg(all(test, target_os = "linux"))]
mod contacts_perf_tests;
#[cfg(test)]
mod contacts_tests;
pub(crate) mod contest_watch;
#[cfg(test)]
mod contest_watch_tests;
pub(crate) mod core_max;
mod credit_costs;
mod credit_transfer;
mod credits;
mod dashpay;
pub(crate) mod errors;
mod flows;
#[cfg(feature = "fuzzing")]
pub mod fuzzing;
mod grant_terms;
mod identity;
mod identity_reads;
mod identity_writes;
mod incoming;
mod input0;
mod invitation_check;
mod invitations;
pub(crate) mod journal;
#[cfg(test)]
mod journal_tests;
pub mod keys_policy;
#[cfg(test)]
mod known_wallets_tests;
pub mod lease;
#[cfg(test)]
mod lock_fee_regtest_tests;
pub(crate) mod lock_inputs;
mod marketplace;
pub(crate) mod money_gate;
#[cfg(test)]
pub(crate) mod money_gate_tests;
mod names;
mod names_check;
mod notifications;
#[cfg(test)]
mod notifications_tests;
mod old_identity;
mod open_sends;
pub(crate) mod own_address_end;
pub(crate) mod payment_locks;
mod payment_sync;
mod payments;
#[cfg(test)]
mod payments_tests;
mod payout_blocks;
mod platform_addresses;
pub(crate) mod platform_fund;
#[cfg(test)]
mod platform_fund_tests;
pub(crate) mod platform_moves;
mod private_details;
#[cfg(test)]
mod private_details_tests;
mod profile;
#[cfg(test)]
mod profile_tests;
mod profiles;
mod takeover;
mod tips;
pub use takeover::TakeoverCheck;
pub use tips::{TipAddresses, TipBinding, TipChange, TipKind};
pub(crate) mod protocol;
pub(crate) mod provenance;
mod recovery;
#[cfg(test)]
mod recovery_tests;
mod registration;
pub(crate) mod registration_flow;
pub(crate) mod registration_ledger;
mod registration_look;
pub(crate) mod registration_platform;
mod registration_rows;
pub(crate) mod registration_sent;
mod registration_shielded;
pub(crate) use payout_blocks::{PaidInBlock, paid_in_blocks};
pub(crate) use registration_shielded::preserve_consumed_proofs;
pub(crate) mod abandoned_payment;
pub use abandoned_payment::AbandonedPayment;
mod earlier_payment;
pub use earlier_payment::KnownPayee;
pub(crate) use earlier_payment::{
    Admitted, Payee, admit_payee, admit_payee_past_locks, admit_under_lock,
    forget_wallet as forget_earlier_payments, payee_paid, turn_to,
};
#[cfg(test)]
pub(crate) use earlier_payment::{Makes, arrived_untold};
#[cfg(test)]
pub(crate) use open_sends::Sends;
pub(crate) use open_sends::after_sends;
#[cfg(test)]
mod own_unlock_tests;
#[cfg(test)]
mod read_bound_tests;
#[cfg(test)]
mod registration_tests;
#[cfg(test)]
mod removal_gate_tests;
mod requests;
pub(crate) mod restore_hold;
#[cfg(test)]
mod restore_hold_tests;
mod restored_locks;
#[cfg(test)]
pub(crate) use restored_locks::add_account as add_top_up_account;
mod reverify;
pub(crate) mod runtime;
#[cfg(test)]
mod runtime_tests;
pub(crate) mod shield_drain;
mod shield_used;
mod shielded;
mod shielded_bound;
#[cfg(test)]
mod shielded_close_tests;
mod shielded_fundraising;
#[cfg(test)]
mod shielded_import_tests;
pub(crate) mod shielded_invoice;
pub(crate) mod shielded_kept;
#[cfg(test)]
mod shielded_kept_tests;
pub(crate) mod shielded_metadata;
pub(crate) mod shielded_move;
pub(crate) mod shielded_payout;
pub(crate) mod shielded_pool;
pub(crate) mod shielded_release;
pub(crate) mod shielded_restored;
#[cfg(test)]
mod shielded_restored_tests;
#[cfg(test)]
pub(crate) mod shielded_tests;
mod shielded_unsent;
pub mod signers;
mod startup;
mod startup_status;
mod status;
mod tokens;
mod tokens_net;
#[cfg(test)]
mod tokens_tests;
mod topup;
#[cfg(test)]
mod topup_restore_tests;
#[cfg(test)]
mod topup_tests;
pub(crate) mod trust;
#[cfg(test)]
mod trust_tests;
mod unfinished;
pub(crate) mod unfinished_auto;
#[cfg(test)]
mod unfinished_conformance;
mod unfinished_funds;
pub(crate) mod unfinished_locks;
#[cfg(test)]
mod unfinished_locks_tests;
mod unfinished_remainder;
mod unfinished_shields;
mod users;
#[cfg(test)]
mod users_tests;
pub(crate) mod withdrawal;

pub use app_connect::{
    ConnectBinding, ConnectChoice, ConnectDocumentType, ConnectDone, ConnectFailure, ConnectGroup,
    ConnectIdentity, ConnectLevel, ConnectQuote, ConnectScope, ConnectSheet, ConnectTerms,
    ConnectToken, ConnectTokenCharge, ConnectTokenCost, ConnectedApp, ConnectedAppKey,
    ConnectedApps, DisconnectDone, DisconnectQuote,
};
pub use app_sign::{SignDone, SignKeyInfo, SignSheet};
pub use app_sign_describe::{SignField, SignItem, SignWarning};
pub(crate) use avatar::{Locks, keyed_lock};
pub use bringup::CREATED_HERE_BUDGET;
pub use contacts::{
    ChannelState, ContactDetail, ContactQuery, ContactSection, ContactSectionPage, ContactSort,
    ContactSummary, ContactsPage, Eligibility, PrivateDetails, PublishState, Relation,
    RequestOutcome, ScannedCode, ScannedContact,
};
pub use credits::{
    CoreMax, CoreMaxArrivalBlock, CoreMaxShort, CostTable, CreditLevel, FundAmount, MaxHeldReason,
    PendingTopUp, StuckTopUpFunding, TopUpFromPlatformOutcome, TopUpFromPlatformQuote,
    TopUpOutcome, TopUpQuote, TopUpState, WithdrawAmount, WithdrawOutcome, WithdrawQuote,
    WithdrawToPlatformOutcome, WithdrawToPlatformQuote, Withdrawal, WithdrawalStatus,
};
pub use dashpay::{BearerSecret, DashPay};
pub use errors::{
    AvatarError, ConnectError, ContactError, CreditsError, IdentityError, InvitationError,
    NameError, PlatformError, ProfileError, RegistrationError, ShieldedError, SignError,
};
pub use flows::{
    BudgetPurpose, BudgetView, DispatchResolution, DispatchResolved, DispatchState, FlowKind,
    GrantAction, GrantRequest, LeaseStateView, LeaseView, ParkReason, PendingDispatch, RevokeCause,
};
pub use grant_terms::PlatformPayment;
pub use identity::{
    FoundBy, FoundIdentity, IdentityDetail, IdentityKeyInfo, IdentityRefresh, IdentitySummary,
    KeyPurpose, KeyType, NamesCheck, SecurityLevel,
};
pub use incoming::{IncomingTransfer, Pool, PurchaseIntent, PurchaseMove};
pub use invitations::{
    InvitationInvalidReason, InvitationStatus, StashedLink, StashedLinkKind, TakenLink,
};
pub use lease::{FlowOutcome, FlowReport, LeaseError, LockPhase, LockReport};
pub use marketplace::{MarketplaceHistoryEvent, MarketplaceHistoryKind, MarketplaceName};
pub use names::{
    ContestContender, ContestState, ContestStatus, NameAvailability, NameOutcome, UserHit,
    UsernameCheck, UsernameRule, UsernameRuleCheck, check_username,
};
pub use notifications::{DashPayEvent, EventKind, EventPage, MAX_NEWS};
pub use old_identity::OldIdentityCheck;
pub use payment_sync::{MoveFor, MovePurpose, PaymentSync, ReviewedMove, Waiting};
pub use payments::{
    ActivityDirection, ActivityFilter, ActivityItem, ActivityPage, ContactPayOutcome,
    ContactPayQuote, Counterparty, LockResolution, PaymentLock, PaymentSource, PayoutState,
};
pub use platform_addresses::{
    MoveToCoreOutcome, MoveToCoreQuote, PendingPlatformFund, PlatformActivity,
    PlatformActivityKind, PlatformActivityState, PlatformAddressBalance, PlatformAddressRow,
    PlatformCancelQuote, PlatformFundOutcome, PlatformFundQuote, PlatformFundState,
    PlatformReceiveAddress, PlatformSendOutcome, PlatformSendQuote, PlatformShieldOutcome,
    PlatformShieldQuote, RecipientProblem, TopUpIntent,
};
pub(crate) use platform_moves::ADDRESS_SENDS_ON_MAINNET;
pub use profile::{
    AvatarCandidate, AvatarChange, AvatarImage, AvatarSize, AvatarSource, CropRect, Profile,
    ProfileBaseline, ProfileEdit, ProfileField, ProfileLimits,
};
pub use registration::{
    FaucetLockKey, FinishReport, InitialProfile, PlatformRegistrationQuote, RegistrationFailure,
    RegistrationFunding, RegistrationInvitation, RegistrationPhase, RegistrationQuote,
    RegistrationRequest, RegistrationStatus, RegistrationWait, ShieldedCheck, ShieldedCheckState,
    ShieldedReadiness,
};
pub use shielded::{
    EarlierPayment, EarlierState, FinishReview, HeldSpend, LaterPayment, MixedShieldQuote,
    PaidFrom, PaidSince, PaymentAnswer, PaymentArrival, PendingShield, SHIELDED_ACTIVATION_VERSION,
    ShieldOutcome, ShieldPayee, ShieldQuote, ShieldRepairCost, ShieldState, ShieldedAccount,
    ShieldedActivity, ShieldedActivityKind, ShieldedActivityStatus, ShieldedAddress,
    ShieldedDirection, ShieldedFundraising, ShieldedInvoice, ShieldedPendingReason,
    ShieldedRefusal, ShieldedScanProgress, ShieldedSendOptions, ShieldedSpendOutcome,
    ShieldedSpendQuote, ShieldedSpendState, ShieldedStatus, ShieldedStoreClosed, ShieldedSyncInfo,
    ShieldedSyncWait, ShieldedViewingKey, StuckShieldFunding, UnrecordedSpend, UnresolvedSpend,
    UnshieldToPlatformOutcome,
};
pub use shielded_move::{
    MAX_TRANSITIONS, MAX_TRANSITIONS_OWN_KEY, ShieldedMost, ShieldedMoveOutcome, ShieldedMoveState,
    ShieldedMoveTo, ShieldedMoveView, ShieldedSpendKind,
};
pub(crate) use shielded_pool::release_keyset_spends;
pub use signers::{
    CountingFundingSigner, VaultContactCrypto, VaultIdentitySigner, VaultPlatformAddressSigner,
    VaultScanKey,
};
pub use startup::{
    AddressSync, DashPayStatus, DashPaySyncStatus, NoIdentityReason, OpenContest,
    ProtocolCompatibility, QuorumSource, StartupStatus, SyncLoop, SyncLoopStatus, SyncPassReport,
};
pub use startup_status::{DashPayStartup, PlatformCadence, SpvState};
pub use status::PlatformStatus;
pub use tokens::{
    TokenBalance, TokenDirection, TokenHistory, TokenInfo, TokenSource, TokenTransfer,
    TokenUnreadable,
};
pub use unfinished::{
    LockFinish, LockKindId, LockOrigin, RecoverQuote, TransfersReport, UnfinishedLock,
    UnfinishedState, UnfinishedTransfers,
};
