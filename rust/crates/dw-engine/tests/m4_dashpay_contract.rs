//! Keeps `docs/contracts/m4-dashpay-engine.md` and the DashPay facade in
//! sync (ROADMAP E0-08):
//!
//! - §3 of the contract is a listing generated from the facade's source.
//!   Any difference fails with a line diff. To approve a change, run with
//!   `DW_BLESS=1` (refused when `CI` is set), review the diff, and run
//!   again without it: the bless run itself always fails.
//! - the facade is an explicit list of files in `src/platform/`; every file
//!   there is either in it or in `NOT_FACADE`, and no `impl DashPay` lives
//!   elsewhere in the crate;
//! - every `pub` item of the facade files is re-exported from `platform`;
//! - every call has a §2 row whose Kind and Errors cells match its
//!   signature, and every §2 row names a call;
//! - the §4 code table matches each error enum's `code()`, variant for
//!   variant, and lists every error enum;
//! - every call not yet implemented returns `platform.not_implemented` with
//!   its own name. A DP task that fills in a body moves the call to
//!   `IMPLEMENTED`;
//! - bearer secrets cannot serialize, print, clone or compare.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dw_engine::platform::*;
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, SessionOptions, WalletId,
};
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use quote::ToTokens;

/// Calls with real bodies.
const IMPLEMENTED: &[&str] = &[
    "NetworkSession.dashpay",
    "DashPay.wallet_id",
    "DashPay.identities",
    "DashPay.set_main_identity",
    "DashPay.discover_identities",
    // DP6-01: the Identities page.
    "DashPay.identity_detail",
    "DashPay.refresh_identity",
    "DashPay.refresh_identities",
    "DashPay.find_identity",
    "check_username",
    "DashPay.name_availability",
    "DashPay.register_name",
    "DashPay.set_main_name",
    "DashPay.main_name",
    // E0-04.P2a: the lease surface.
    "NetworkSession.begin_flow",
    "NetworkSession.end_flow",
    "NetworkSession.leases",
    "DashPay.grant_request",
    "DashPay.dispatch_status",
    // E0-10b: the status card's quorum source.
    "DashPay.sync_status",
    // 1.0 C2: Platform protocol compatibility.
    "NetworkSession.protocol_compatibility",
    // Whether a payment that moves Dash first can start.
    "NetworkSession.payment_sync",
    "NetworkSession.payment_waits",
    "NetworkSession.payment_waits_no_more",
    "NetworkSession.no_draft_waits",
    "NetworkSession.payment_is_waiting",
    "NetworkSession.hold_sync",
    "NetworkSession.set_sync_on_hold",
    // DP2-01: the contacts read model.
    "DashPay.contacts",
    "DashPay.contact",
    "DashPay.pending_setup_count",
    // DP2-03: user search, links and scans.
    "DashPay.search_users",
    "DashPay.resolve_user",
    "DashPay.my_user_link",
    "DashPay.verify_scanned",
    // DP1-02: registration.
    "DashPay.registration_quote",
    "DashPay.start_registration",
    "DashPay.start_registration_past_unknown_funding",
    "DashPay.registrations",
    "DashPay.resume_registration",
    "DashPay.registration_resume_grant",
    "DashPay.discard_registration",
    "DashPay.finish_asset_locks",
    "DashPay.prepare_faucet_lock",
    // DP2-02: contact requests, eligibility and the key upgrade.
    "DashPay.eligibility",
    "DashPay.send_request",
    "DashPay.accept_request",
    "DashPay.ignore",
    "DashPay.unignore",
    "DashPay.enable_dashpay_keys",
    // DP2-04: private details.
    "DashPay.set_private_details",
    // DP2-05: the notifications feed.
    "DashPay.events",
    "DashPay.unread_count",
    "DashPay.mark_read",
    // DP1-06: credits.
    "DashPay.refresh_balance",
    "DashPay.cost_table",
    "DashPay.top_up_quote",
    "DashPay.top_up",
    "DashPay.pending_top_ups",
    "DashPay.resume_top_up",
    "DashPay.resolve_top_up",
    // DP1-10: stuck top-up fundings for Repair.
    "DashPay.stuck_top_up_fundings",
    // DP1-04: the contest watch.
    "DashPay.contest_status",
    // DP3-01: the per-contact payment lock.
    "DashPay.payment_lock",
    "DashPay.resolve_payment_lock",
    // DP3-02: contact payments.
    "DashPay.contact_activity",
    "DashPay.frequent_contacts",
    // C5-0: contact payments from the Shielded or Platform balance.
    "DashPay.contact_pay_quote",
    "DashPay.contact_pay",
    // BL-153: the banner state.
    "DashPay.status",
    // DP4-01: profiles.
    "DashPay.profile",
    "DashPay.profile_limits",
    "DashPay.update_profile",
    "DashPay.tip_addresses",
    "DashPay.update_tip_address",
    "DashPay.preview_tip_address",
    "DashPay.unowned_tip_addresses",
    "DashPay.replace_tip_addresses",
    // DP5-01: the link stash; DP5-02: `invitation_status`.
    "NetworkSession.stash_link",
    "NetworkSession.stashed_links",
    "NetworkSession.take_stashed_link",
    "NetworkSession.forget_stashed_link",
    "NetworkSession.stash_invitation",
    "NetworkSession.pending_invitations",
    "NetworkSession.forget_invitation",
    "NetworkSession.invitation_status",
    // DP4-02: the avatar pipeline and the pictures toggle.
    "DashPay.prepare_avatar",
    "DashPay.avatar_upload_available",
    "DashPay.upload_avatar",
    "DashPay.avatar",
    "NetworkSession.load_contact_pictures",
    "NetworkSession.set_load_contact_pictures",
    // DP6-02: withdrawals.
    "DashPay.withdraw_quote",
    "DashPay.withdraw",
    "DashPay.withdrawals",
    "DashPay.withdrawal_delivered",
    // C-routes C6a-1: credits to an own Platform address.
    "DashPay.withdraw_to_platform_quote",
    "DashPay.withdraw_to_platform",
    // C-routes C3a: the top-up from the Platform addresses.
    "DashPay.top_up_from_platform_quote",
    "DashPay.top_up_from_platform",
    // Release 0.1 (lane E2): the Platform addresses.
    "DashPay.platform_addresses",
    "DashPay.platform_activity",
    "DashPay.incoming_transfers",
    "DashPay.purchase_moves",
    "DashPay.sync_platform_addresses",
    "DashPay.move_to_core_quote",
    "DashPay.move_to_core",
    // 0.2 X1b slice 1: Platform receive and sends.
    "DashPay.platform_receive_address",
    "DashPay.platform_send_quote",
    "DashPay.platform_send",
    "DashPay.platform_send_grant",
    "DashPay.platform_send_bind",
    // #762: the cancel of a held withdrawal or contact payout.
    "DashPay.platform_cancel_quote",
    "DashPay.platform_cancel",
    // 0.2 X1b slice 1: "Add from Dash wallet".
    "DashPay.platform_fund_quote",
    "DashPay.platform_fund",
    "DashPay.pending_platform_funds",
    "DashPay.resume_platform_fund",
    // 1.0 C1a-1: the quote of a move into Shielded.
    "DashPay.platform_shield_quote",
    // The move itself: one Shield transition from the addresses.
    "DashPay.platform_shield",
    // 0.1 E1: shielded funds.
    "DashPay.shielded_status",
    "DashPay.shielded_sync_info",
    "DashPay.shielded_sync",
    "DashPay.shielded_receive_address",
    "DashPay.shielded_fundraising",
    "DashPay.reveal_shielded_viewing_key",
    "DashPay.shielded_new_address",
    "DashPay.shield_quote",
    "DashPay.shield_payment_quote",
    "DashPay.shield_payment",
    "DashPay.earlier_payments",
    "DashPay.abandoned_payments",
    "DashPay.check_payee",
    "DashPay.earlier_warned",
    "DashPay.answer_earlier_payment",
    "DashPay.shield_from_core",
    "DashPay.resume_shield",
    "DashPay.shield_mixed_quote",
    "DashPay.stuck_shield_fundings",
    "DashPay.shield_mixed_coins",
    "DashPay.shielded_send_quote",
    "DashPay.shielded_send",
    "DashPay.unshield_quote",
    "DashPay.unshield_to_core",
    "DashPay.unshield_to_platform_quote",
    "DashPay.unshield_to_platform",
    "DashPay.shielded_move_quote",
    "DashPay.shielded_most",
    "DashPay.shielded_move",
    "DashPay.shielded_move_finish",
    "DashPay.cancel_move_check",
    "DashPay.shielded_move_dismiss",
    "DashPay.stop_purchase_moves",
    "DashPay.shielded_moves",
    "DashPay.shielded_history",
    // 0.2 RECOVERY: unfinished transfers.
    "DashPay.unfinished_transfers",
    "DashPay.finish_transfer",
    // #402: recovering a partly used transfer to Shielded.
    "DashPay.recover_transfer_quote",
    "DashPay.recover_transfer",
    // 1.0 F24: App Connect sign-ins, connected apps and disconnect.
    "DashPay.app_connect_sheet",
    "DashPay.app_connect_quote",
    "DashPay.app_connect_approve",
    "DashPay.app_connect_retry_send",
    "DashPay.app_connect_list",
    "DashPay.app_connect_disconnect_quote",
    "DashPay.app_connect_disconnect",
    // DIP pasta-app-connect: dashpay://sign transition signing.
    "DashPay.app_sign_sheet",
    "DashPay.app_sign_approve",
    "DashPay.app_sign_forget",
    "DashPay.app_sign_retry_broadcast",
    // #1386: marketplace browse.
    "DashPay.refresh_usernames",
    "DashPay.search_marketplace_names",
    "DashPay.marketplace_name_state",
    "DashPay.marketplace_name_history",
    // #1386: marketplace trade.
    "DashPay.set_name_price",
    "DashPay.delist_name",
    "DashPay.purchase_name",
    "DashPay.transfer_name",
    // Moving a username with a raw key of its old identity.
    "DashPay.old_identity_check",
    "DashPay.old_identity_transfer",
    // Bringing an identity into the wallet with its MASTER key.
    "DashPay.takeover_check",
    "DashPay.take_over_identity",
    // Platform tokens.
    "DashPay.token_balances",
    "DashPay.token_history",
    "DashPay.add_token",
    "DashPay.cancel_add_token",
    "DashPay.remove_token",
    "DashPay.token_transfer",
    "DashPay.shielded_token_quote",
    "DashPay.shielded_token_transfer",
];

/// The facade's files in `src/platform/` (m4-dashpay-engine.md §0). A new
/// file there must join this list or `NOT_FACADE`.
const FACADE: &[&str] = &[
    "app_connect.rs",
    "app_sign.rs",
    "app_sign_describe.rs",
    "contacts.rs",
    "credits.rs",
    "dashpay.rs",
    "errors.rs",
    "flows.rs",
    "identity.rs",
    "incoming.rs",
    "invitations.rs",
    "marketplace.rs",
    "names.rs",
    "notifications.rs",
    "old_identity.rs",
    "payment_sync.rs",
    "payments.rs",
    "platform_addresses.rs",
    "profile.rs",
    "registration.rs",
    "shielded.rs",
    "startup.rs",
    "takeover.rs",
    "tips.rs",
    "tokens.rs",
    "unfinished.rs",
];

/// Files of `src/platform/` that are not part of the facade: the module
/// root, the vault signers (E0-03), `platform-status` (E0-02), the
/// identity key policy (DP1-01), the bring-up runtime (E0-05), the names
/// network seam and session tests (DP1-03), the changeset tap and trust
/// records (E0-06), the lease table and dispatch fence (E0-04) and the
/// quorum provider and its re-fetch (E0-10b), the contacts read model, its
/// usernames and its tests (DP2-01), user search, links and scans with
/// their tests (DP2-03), the registration state machine, its row
/// encodings and tests (DP1-02), and the contact-request writes, their
/// network seam and tests, and the identity write locks (DP2-02), the
/// private details' publish and settle with their tests (DP2-04), the
/// bell's session tests (DP2-05), the credit costs, the balance refreshes
/// and the top-up flow with its tests (DP1-06), the contest watch with
/// its tests (DP1-04), the contact payment locks (DP3-01), contact
/// payment attribution with its tests (DP3-02), and the DashPay status's
/// rules with their tests (BL-153), the profile reads and writes with
/// their tests (DP4-01), the names checks (DP1-08), and the avatar
/// pipeline's guard, decoder, cache and tests (DP4-02), the mobile
/// wallets' dHash (DP4-03 D27), the Identities page's reads with their
/// tests (DP6-01), the withdrawal with its network seam and tests (DP6-02),
/// the invitation checks with their tests (DP5-02), the network's
/// protocol version (release 0.1), the shielded funds' library side
/// with its tests (0.1 E1) and their one-transition note bound, the unfinished transfers' kinds and runner
/// with their tests (0.2 recovery), the input-0 planner with its tests
/// (1.0 C1a-1), the credit transfer to an own Platform address with its
/// tests (1.0 C6a-1), the Shielded-funded identity create (1.0 C4b-2),
/// the Shielded balance's fundraising address and viewing key with their
/// tests, the parsers dw-fuzz drives (H-02, `fuzzing` feature), the kill -9
/// rows' test folders (H-03), and App Connect's network seam, rules and
/// tests (1.0 F24).
const NOT_FACADE: &[&str] = &[
    "address_transitions.rs",
    "address_transitions_tests.rs",
    "app_connect_net.rs",
    "app_connect_plan.rs",
    "app_connect_tests.rs",
    "app_sign_net.rs",
    "app_sign_system.rs",
    "app_sign_tests.rs",
    "app_sign_tokens.rs",
    "attribution.rs",
    "avatar.rs",
    "avatar_cache.rs",
    "avatar_dhash.rs",
    "avatar_fetch.rs",
    "avatar_image.rs",
    "avatar_tests",
    "avatar_tests.rs",
    "balances.rs",
    "banner.rs",
    "banner_tests.rs",
    "bringup.rs",
    "close_unload_gate_tests.rs",
    "coin_choice.rs",
    "coin_choice_tests.rs",
    "contact_addresses.rs",
    "contact_names.rs",
    "contact_payout.rs",
    "contacts_model.rs",
    "contacts_perf_tests.rs",
    "contacts_tests",
    "contacts_tests.rs",
    "contest_watch.rs",
    "contest_watch_tests.rs",
    "core_max.rs",
    "core_max_fund_tests.rs",
    "core_max_lib_tests.rs",
    "core_max_tests.rs",
    "credit_costs.rs",
    "credit_transfer.rs",
    "credit_transfer_tests.rs",
    "abandoned_payment.rs",
    "earlier_payment.rs",
    "fee_bound_tests.rs",
    "fuzzing.rs",
    "grant_terms.rs",
    "identity_reads.rs",
    "identity_tests.rs",
    "identity_writes.rs",
    "incoming_tests.rs",
    "input0.rs",
    "input0_tests.rs",
    "invitation_check.rs",
    "invitation_check_tests.rs",
    "journal.rs",
    "journal_tests.rs",
    "keys_policy.rs",
    "known_wallets_tests.rs",
    "lease",
    "lock_fee_regtest_tests.rs",
    "lock_inputs.rs",
    "lock_inputs_tests.rs",
    "mod.rs",
    "money_gate.rs",
    "money_gate_tests.rs",
    "names_check.rs",
    "names_net.rs",
    "notifications_tests.rs",
    "old_identity_tests.rs",
    "own_unlock_tests.rs",
    "open_sends.rs",
    "payment_locks.rs",
    "payments_tests.rs",
    "payout_blocks.rs",
    "private_details.rs",
    "private_details_tests.rs",
    "profile_tests.rs",
    "profiles.rs",
    "platform_fund.rs",
    "platform_fund_tests.rs",
    "platform_fund_tests",
    "platform_moves.rs",
    "platform_held_exit_tests.rs",
    "platform_held_cancel_exit_tests.rs",
    "platform_mainnet_flag_tests.rs",
    "platform_moves_tests.rs",
    "platform_register.rs",
    "platform_register_tests.rs",
    "platform_shield_tests.rs",
    "platform_top_up_tests.rs",
    "protocol.rs",
    "provenance.rs",
    "read_bound_tests.rs",
    "recovery.rs",
    "recovery_tests.rs",
    "requests.rs",
    "requests_net.rs",
    "requests_tests",
    "requests_tests.rs",
    "reverify.rs",
    "names_tests.rs",
    "registration_flow.rs",
    "registration_ledger.rs",
    "registration_look.rs",
    "registration_platform.rs",
    "registration_platform_tests.rs",
    "registration_rows.rs",
    "registration_shielded.rs",
    "registration_tests",
    "registration_tests.rs",
    "removal_gate_tests.rs",
    "restore_hold.rs",
    "restore_hold_tests.rs",
    "restored_locks.rs",
    "runtime.rs",
    "runtime_tests.rs",
    "shield_drain.rs",
    "shield_drain_lib_tests.rs",
    "shield_drain_tests.rs",
    "shielded",
    "shield_used.rs",
    "shielded_bound.rs",
    "shielded_close_tests.rs",
    "shielded_dispatch_tests.rs",
    "shielded_disposition_tests.rs",
    "shielded_executed_tests.rs",
    "shielded_fundraising.rs",
    "shielded_fundraising_tests.rs",
    "shielded_fundraising_vector_tests.rs",
    "shielded_history_restart_tests.rs",
    "shielded_import_tests.rs",
    "shielded_invoice.rs",
    "shielded_kept.rs",
    "shielded_kept_tests.rs",
    "shielded_metadata.rs",
    "shielded_move.rs",
    "shielded_paid_from_core_tests.rs",
    "shielded_payout.rs",
    "shielded_pool.rs",
    "shielded_quit_tests.rs",
    "shielded_release.rs",
    "shielded_restored.rs",
    "shielded_restored_tests.rs",
    "shielded_scan_cut_tests.rs",
    "shielded_status_lock_tests.rs",
    "shielded_store_drain_tests.rs",
    "shielded_tests",
    "shielded_tests.rs",
    "shielded_unsent.rs",
    "shielded_unsent_tests.rs",
    "signers.rs",
    "startup_status.rs",
    "status.rs",
    "tokens_net.rs",
    "takeover_tests.rs",
    "tokens_tests.rs",
    "topup.rs",
    "topup_restore_tests.rs",
    "topup_tests",
    "topup_tests.rs",
    "trust.rs",
    "trust_tests.rs",
    "unconfirmed.rs",
    "used_nonce.rs",
    "used_nonce_tests.rs",
    "unfinished_auto.rs",
    "unfinished_auto_tests.rs",
    "unfinished_conformance.rs",
    "unfinished_funds.rs",
    "unfinished_locks.rs",
    "unfinished_locks_tests.rs",
    "unfinished_remainder.rs",
    "unfinished_remainder_tests.rs",
    "unfinished_shields.rs",
    "users.rs",
    "users_tests.rs",
    "withdrawal.rs",
    "withdrawal_tests",
    "withdrawal_tests.rs",
];

const BEGIN: &str = "<!-- BEGIN GENERATED: dashpay-surface -->";
const END: &str = "<!-- END GENERATED: dashpay-surface -->";

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn platform_dir() -> PathBuf {
    manifest_dir().join("src/platform")
}

fn contract_path() -> PathBuf {
    manifest_dir().join("../../../docs/contracts/m4-dashpay-engine.md")
}

/// The contract with LF line endings, whatever the checkout did.
fn contract() -> String {
    std::fs::read_to_string(contract_path())
        .expect("read m4-dashpay-engine.md")
        .replace("\r\n", "\n")
}

fn parse(path: &Path) -> syn::File {
    let text = std::fs::read_to_string(path).expect("read source");
    syn::parse_file(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The facade's source files, in `FACADE` order, parsed.
fn facade_sources() -> Vec<(String, syn::File)> {
    FACADE
        .iter()
        .map(|name| (name.to_string(), parse(&platform_dir().join(name))))
        .collect()
}

/// Every Rust file under `dir`, recursively.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every file of `src/platform/` is classified, and the facade's methods
/// live only in facade files, so the listing cannot miss part of the
/// surface.
#[test]
fn the_facade_file_list_is_complete() {
    assert!(FACADE.windows(2).all(|w| w[0] < w[1]), "keep FACADE sorted");
    let mut unclassified: Vec<String> = std::fs::read_dir(platform_dir())
        .expect("read src/platform")
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !FACADE.contains(&n.as_str()) && !NOT_FACADE.contains(&n.as_str()))
        .collect();
    unclassified.sort();
    assert!(
        unclassified.is_empty(),
        "classify these src/platform entries as FACADE or NOT_FACADE: {unclassified:?}"
    );

    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    let facade: BTreeSet<PathBuf> = FACADE.iter().map(|n| platform_dir().join(n)).collect();
    for path in files.iter().filter(|p| !facade.contains(*p)) {
        let stray = parse(path).items.iter().any(|item| {
            matches!(item, syn::Item::Impl(i) if i.trait_.is_none() && tidy(&i.self_ty) == "DashPay")
        });
        assert!(
            !stray,
            "{}: `impl DashPay` outside the facade files",
            path.display()
        );
    }
}

fn errors_source() -> syn::File {
    parse(&platform_dir().join("errors.rs"))
}

// ---------------------------------------------------------------------------
// The generated listing
// ---------------------------------------------------------------------------

/// `quote`'s token text with the spacing rustfmt would use.
fn tidy(tokens: impl ToTokens) -> String {
    let mut s = tokens.to_token_stream().to_string();
    for (from, to) in [
        (" :: ", "::"),
        ("< ", "<"),
        (" <", "<"),
        (" >", ">"),
        (" ,", ","),
        ("& ", "&"),
        (" : ", ": "),
        ("( ", "("),
        (" )", ")"),
        ("# [", "#["),
        (" !", "!"),
        // rustfmt's trailing comma in a wrapped argument list
        (",)", ")"),
    ] {
        s = s.replace(from, to);
    }
    // `name (` → `name(`; a bare replace would also glue `-> (` and `: (`.
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        let glued = c == ' '
            && s[i + 1..].starts_with('(')
            && out.ends_with(|p: char| p.is_alphanumeric() || p == '_');
        if !glued {
            out.push(c);
        }
    }
    out
}

fn is_pub(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

/// The attributes that change a binding's or the JSON's view of an item:
/// `derive`, `serde` and `cfg`.
fn shape_attrs(attrs: &[syn::Attribute]) -> impl Iterator<Item = String> {
    attrs
        .iter()
        .filter(|a| {
            ["derive", "serde", "cfg"]
                .iter()
                .any(|i| a.path().is_ident(i))
        })
        .map(tidy)
}

fn attr_lines(attrs: &[syn::Attribute], indent: &str) -> String {
    shape_attrs(attrs)
        .map(|a| format!("{indent}{a}\n"))
        .collect()
}

/// `name: Type`, or `Type` for a tuple field, after its shape attributes.
fn field(f: &syn::Field) -> String {
    let attrs: String = shape_attrs(&f.attrs).map(|a| a + " ").collect();
    match &f.ident {
        Some(name) => format!("{attrs}{name}: {}", tidy(&f.ty)),
        None => format!("{attrs}{}", tidy(&f.ty)),
    }
}

/// A variant's fields on one line.
fn variant_fields(fields: &syn::Fields) -> String {
    let list = fields.iter().map(field).collect::<Vec<_>>().join(", ");
    match fields {
        syn::Fields::Unit => String::new(),
        syn::Fields::Unnamed(_) => format!("({list})"),
        syn::Fields::Named(_) => format!(" {{ {list} }}"),
    }
}

/// A struct's public fields, named ones one per line as rustfmt writes
/// them; private fields collapse into `..`.
fn struct_body(fields: &syn::Fields) -> String {
    let mut list: Vec<String> = fields
        .iter()
        .filter(|f| is_pub(&f.vis))
        .map(|f| format!("pub {}", field(f)))
        .collect();
    let hidden = list.len() < fields.len();
    match fields {
        syn::Fields::Unit => ";\n".into(),
        syn::Fields::Unnamed(_) => {
            if hidden {
                list.push("..".into());
            }
            format!("({});\n", list.join(", "))
        }
        syn::Fields::Named(_) => {
            let mut body: String = list.iter().map(|f| format!("    {f},\n")).collect();
            if hidden {
                body.push_str("    ..\n");
            }
            format!(" {{\n{body}}}\n")
        }
    }
}

fn pub_fns(i: &syn::ItemImpl) -> impl Iterator<Item = &syn::ImplItemFn> {
    i.items.iter().filter_map(|it| match it {
        syn::ImplItem::Fn(f) if is_pub(&f.vis) => Some(f),
        _ => None,
    })
}

fn signature(sig: &syn::Signature) -> String {
    format!("pub {};", tidy(sig))
}

fn listing() -> String {
    let mut out = String::new();
    for (name, file) in facade_sources() {
        out.push_str(&format!("// src/platform/{name}\n"));
        for item in file.items {
            match item {
                syn::Item::Struct(s) if is_pub(&s.vis) => {
                    out.push_str(&attr_lines(&s.attrs, ""));
                    out.push_str(&format!("pub struct {}", s.ident));
                    out.push_str(&struct_body(&s.fields));
                }
                syn::Item::Enum(e) if is_pub(&e.vis) => {
                    out.push_str(&attr_lines(&e.attrs, ""));
                    out.push_str(&format!("pub enum {} {{\n", e.ident));
                    for v in &e.variants {
                        out.push_str(&attr_lines(&v.attrs, "    "));
                        out.push_str(&format!("    {}{},\n", v.ident, variant_fields(&v.fields)));
                    }
                    out.push_str("}\n");
                }
                // Trait impls change what a type can do (serialize, print,
                // convert) without changing its shape: list every header.
                syn::Item::Impl(i) if i.trait_.is_some() => {
                    let (_, path, _) = i.trait_.as_ref().unwrap();
                    out.push_str(&attr_lines(&i.attrs, ""));
                    out.push_str(&format!("impl {} for {};\n", tidy(path), tidy(&i.self_ty)));
                }
                syn::Item::Impl(i) => {
                    let fns: Vec<String> = pub_fns(&i)
                        .map(|f| {
                            format!(
                                "{}    {}\n",
                                attr_lines(&f.attrs, "    "),
                                signature(&f.sig)
                            )
                        })
                        .collect();
                    if !fns.is_empty() {
                        out.push_str(&attr_lines(&i.attrs, ""));
                        out.push_str(&format!("impl {} {{\n", tidy(&i.self_ty)));
                        out.extend(fns);
                        out.push_str("}\n");
                    }
                }
                syn::Item::Fn(f) if is_pub(&f.vis) => {
                    out.push_str(&attr_lines(&f.attrs, ""));
                    out.push_str(&format!("{}\n", signature(&f.sig)));
                }
                syn::Item::Const(c) if is_pub(&c.vis) => {
                    out.push_str(&format!("pub const {}: {};\n", c.ident, tidy(&c.ty)));
                }
                syn::Item::Type(t) if is_pub(&t.vis) => {
                    out.push_str(&format!("pub type {} = {};\n", t.ident, tidy(&t.ty)));
                }
                syn::Item::Use(u) if is_pub(&u.vis) => {
                    out.push_str(&format!("pub use {};\n", tidy(&u.tree)));
                }
                // A macro at item level can generate API.
                syn::Item::Macro(m) => out.push_str(&format!("{};\n", tidy(&m.mac))),
                _ => {}
            }
        }
    }
    out
}

/// The generated region as the contract should hold it.
fn region(listing: &str) -> String {
    format!("\n\n```rust\n{listing}```\n\n")
}

/// The listing recorded in a region.
fn recorded(region: &str) -> String {
    region
        .split_once("```rust\n")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(l, _)| l.to_string())
        .unwrap_or_default()
}

/// A line diff (`-` old, `+` new) from the longest common subsequence.
fn diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push_str(&format!("+ {}\n", b[j]));
            j += 1;
        } else {
            out.push_str(&format!("- {}\n", a[i]));
            i += 1;
        }
    }
    out
}

#[test]
fn surface_listing_matches_the_contract() {
    let doc = contract();
    let start = doc.find(BEGIN).expect("BEGIN marker") + BEGIN.len();
    let end = doc.find(END).expect("END marker");
    let listing = listing();
    let want = region(&listing);
    let have = &doc[start..end];
    if have == want {
        return;
    }

    let old_listing = recorded(have);
    eprintln!(
        "m4-dashpay-engine.md §3 differs from the facade.\n--- contract §3\n+++ source\n{}",
        diff(&old_listing, &listing)
    );
    if std::env::var_os("DW_BLESS").is_none() {
        panic!(
            "§3 is out of date (diff above). If the change is deliberate, run with DW_BLESS=1, \
             review the diff and re-run."
        );
    }
    if std::env::var_os("CI").is_some() {
        panic!("refusing DW_BLESS under CI: approve contract changes locally");
    }
    let blessed = format!("{}{want}{}", &doc[..start], &doc[end..]);
    std::fs::write(contract_path(), blessed).expect("write contract");
    panic!("blessed §3; review the diff above and re-run without DW_BLESS");
}

/// Every `pub` type and function of the facade files is re-exported from
/// `platform` by name, and nothing else is.
#[test]
fn every_public_item_is_re_exported() {
    let mut declared = BTreeSet::new();
    let mut modules = BTreeSet::new();
    for (name, file) in facade_sources() {
        modules.insert(name.trim_end_matches(".rs").to_string());
        for item in file.items {
            let ident = match item {
                syn::Item::Struct(s) if is_pub(&s.vis) => s.ident,
                syn::Item::Enum(e) if is_pub(&e.vis) => e.ident,
                syn::Item::Fn(f) if is_pub(&f.vis) => f.sig.ident,
                syn::Item::Const(c) if is_pub(&c.vis) => c.ident,
                syn::Item::Type(t) if is_pub(&t.vis) => t.ident,
                _ => continue,
            };
            declared.insert(ident.to_string());
        }
    }
    let mut exported = BTreeSet::new();
    for item in parse(&platform_dir().join("mod.rs")).items {
        let syn::Item::Use(u) = item else { continue };
        let syn::UseTree::Path(p) = &u.tree else {
            continue;
        };
        if !modules.contains(&p.ident.to_string()) {
            continue;
        }
        match &*p.tree {
            syn::UseTree::Name(n) => {
                exported.insert(n.ident.to_string());
            }
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    match t {
                        syn::UseTree::Name(n) => exported.insert(n.ident.to_string()),
                        other => panic!("re-export names one by one: {}", tidy(other)),
                    };
                }
            }
            other => panic!("re-export names one by one: {}", tidy(other)),
        }
    }
    assert_eq!(
        declared, exported,
        "platform/mod.rs re-exports vs pub items"
    );
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

struct Call {
    kind: &'static str,
    /// The `E` of `Result<_, E>`; `None` for a call that cannot fail.
    error: Option<String>,
}

fn call(sig: &syn::Signature, free: bool) -> Call {
    let error = match &sig.output {
        syn::ReturnType::Type(_, ty) => tidy(ty)
            .strip_prefix("Result<")
            .and_then(|r| r.rsplit_once(", "))
            .map(|(_, e)| e.trim_end_matches('>').to_string()),
        syn::ReturnType::Default => None,
    };
    let kind = match (free, sig.asyncness.is_some()) {
        (true, _) => "free, pure",
        (false, true) => "async",
        (false, false) => "sync",
    };
    Call { kind, error }
}

/// The facade's calls, keyed by the name a stub reports:
/// `"DashPay.<method>"`, `"NetworkSession.<method>"` or a free function's.
fn facade_calls() -> BTreeMap<String, Call> {
    let mut calls = BTreeMap::new();
    for (_, file) in facade_sources() {
        for item in file.items {
            match item {
                syn::Item::Impl(i) if i.trait_.is_none() => {
                    let owner = tidy(&i.self_ty);
                    if owner == "DashPay" || owner == "NetworkSession" {
                        for f in pub_fns(&i) {
                            let name = format!("{owner}.{}", f.sig.ident);
                            calls.insert(name, call(&f.sig, false));
                        }
                    }
                }
                syn::Item::Fn(f) if is_pub(&f.vis) => {
                    calls.insert(f.sig.ident.to_string(), call(&f.sig, true));
                }
                _ => {}
            }
        }
    }
    calls
}

/// The §2 rows as cells, keyed like `facade_calls`: a first cell
/// `Owner.call(…)` names its owner, a free function's row has the Kind
/// `free, pure`, and any other row is a `DashPay` call.
fn call_rows() -> BTreeMap<String, Vec<String>> {
    let doc = contract();
    let section = &doc[doc.find("## 2. Calls").expect("§2")..doc.find("## 3.").expect("§3")];
    let mut rows = BTreeMap::new();
    for line in section.lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<String> = line
            .trim_matches('|')
            .split(" | ")
            .map(|c| c.trim().to_string())
            .collect();
        let name = cells[0].trim_start_matches('`').split('(').next().unwrap();
        let key = if name.contains('.') || cells[1] == "free, pure" {
            name.to_string()
        } else {
            format!("DashPay.{name}")
        };
        assert!(
            rows.insert(key.clone(), cells).is_none(),
            "two §2 rows for {key}"
        );
    }
    rows
}

#[test]
fn call_rows_match_the_signatures() {
    let mut rows = call_rows();
    for (name, call) in facade_calls() {
        let cells = rows
            .remove(&name)
            .unwrap_or_else(|| panic!("{name} has no §2 row"));
        assert_eq!(cells[1], call.kind, "{name}: §2 Kind");
        let errors = cells.last().unwrap();
        match &call.error {
            Some(e) => assert!(
                errors.starts_with(&format!("`{e}`")),
                "{name}: §2 Errors is `{errors}`, the signature says {e}"
            ),
            None => assert_eq!(errors, "—", "{name} cannot fail"),
        }
    }
    let orphans: Vec<&String> = rows.keys().collect();
    assert!(orphans.is_empty(), "§2 rows for no call: {orphans:?}");
}

// ---------------------------------------------------------------------------
// Error codes
// ---------------------------------------------------------------------------

/// The codes of the §4 row whose first cell is `` `name` ``, sorted.
fn contract_row(name: &str) -> Vec<String> {
    let doc = contract();
    let prefix = format!("| `{name}` |");
    let row = doc
        .lines()
        .find(|l| l.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no {name} row in m4-dashpay-engine.md §4"));
    let mut codes: Vec<String> = row
        .split('`')
        .skip(3)
        .step_by(2)
        .map(String::from)
        .collect();
    codes.sort_unstable();
    codes
}

/// A variant that wraps another error enum and passes its code through.
fn is_wrapper(v: &syn::Variant) -> bool {
    match &v.fields {
        syn::Fields::Unnamed(u) if u.unnamed.len() == 1 => {
            let ty = tidy(&u.unnamed[0].ty);
            ty.strip_prefix("Box<")
                .and_then(|t| t.strip_suffix('>'))
                .unwrap_or(&ty)
                .ends_with("Error")
        }
        _ => false,
    }
}

/// The error enums of errors.rs with the variants that carry their own
/// code, in order.
fn error_enums() -> BTreeMap<String, Vec<String>> {
    errors_source()
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Enum(e) => Some((
                e.ident.to_string(),
                e.variants
                    .iter()
                    .filter(|v| !is_wrapper(v))
                    .map(|v| v.ident.to_string())
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

/// `InsufficientCredits` → `insufficient_credits`.
fn snake(ident: &str) -> String {
    let mut out = String::new();
    for (i, c) in ident.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Checks `samples` (one per own variant of `name`, in order) against the
/// variants' names and the contract's §4 row.
fn check_domain<E: std::fmt::Debug>(
    enums: &BTreeMap<String, Vec<String>>,
    name: &str,
    samples: &[E],
    code: fn(&E) -> &'static str,
) {
    let variants = &enums[name];
    assert_eq!(
        samples.len(),
        variants.len(),
        "{name}: the test needs one sample per variant"
    );
    for (sample, variant) in samples.iter().zip(variants) {
        assert!(
            format!("{sample:?}").starts_with(variant.as_str()),
            "{name}: the samples must follow the variant order ({variant})"
        );
        let suffix = code(sample).rsplit('.').next().unwrap();
        let expected = match (name, variant.as_str()) {
            ("ContactError", "IsSelf") => "self".to_string(),
            ("PlatformError", "SessionOff") => "unavailable".to_string(),
            // A move's last transition under the minimum is a minimum's refusal too.
            ("ShieldedError", "MoveUnderMinimum") => "below_minimum".to_string(),
            ("CreditsError", "MaxHeld") | ("ShieldedError", "MaxHeld") => {
                "coins_locked".to_string()
            }
            (_, v) => snake(v),
        };
        assert_eq!(
            suffix,
            expected,
            "{name}::{variant} has code {}",
            code(sample)
        );
    }
    let mut codes: Vec<&str> = samples.iter().map(code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes, contract_row(name), "{name}: §4 row");
}

#[test]
fn error_codes_match_the_contract() {
    let enums = error_enums();
    let s = String::new;
    check_domain(
        &enums,
        "PlatformError",
        &[
            PlatformError::Unavailable,
            PlatformError::SessionOff,
            PlatformError::Timeout,
            PlatformError::ProofInvalid,
            PlatformError::TrustMismatch,
            PlatformError::ContextUnavailable,
            PlatformError::SignerUnavailable,
            PlatformError::SeedMismatch,
            PlatformError::InsufficientCredits {
                needed: 0,
                available: 0,
            },
            PlatformError::GrantInvalid,
            PlatformError::GrantExceeded {
                purpose: BudgetPurpose::Credits,
                needed: 0,
                remaining: 0,
            },
            PlatformError::BroadcastUnknown { artifact: s() },
            PlatformError::WillBeSent { artifact: s() },
            PlatformError::Cancelled,
            PlatformError::Restored,
            PlatformError::NeedsGrant {
                purpose: BudgetPurpose::Funding,
            },
            PlatformError::LeaseRevoked {
                cause: RevokeCause::Lock,
            },
            PlatformError::LeaseExpired,
            PlatformError::FeatureOff { feature: s() },
            PlatformError::SyncNotReady {
                state: PaymentSync::Stopped,
            },
            PlatformError::NotImplemented { call: s() },
            PlatformError::PriceChanged {
                expected: 2,
                listed: 3,
            },
            PlatformError::NotForSale,
            PlatformError::InvalidArgument { detail: s() },
            PlatformError::NetworkNotOpen,
            PlatformError::WalletNotFound,
            PlatformError::GapLimit,
            PlatformError::RescanInterrupted,
            PlatformError::Storage { detail: s() },
            PlatformError::Internal { detail: s() },
        ],
        PlatformError::code,
    );
    check_domain(
        &enums,
        "IdentityError",
        &[
            IdentityError::NotFound,
            IdentityError::KeysMissing {
                purpose: KeyPurpose::Encryption,
            },
        ],
        IdentityError::code,
    );
    check_domain(
        &enums,
        "ProfileError",
        &[
            ProfileError::TooLong {
                field: ProfileField::DisplayName,
                length: 26,
                max: 25,
            },
            ProfileError::Empty,
            ProfileError::Conflict { current: None },
            ProfileError::UnsupportedContract,
        ],
        ProfileError::code,
    );
    check_domain(
        &enums,
        "RegistrationError",
        &[
            RegistrationError::InProgress { draft: s() },
            RegistrationError::FundingInsufficient {
                needed: 0,
                available: 0,
                held: None,
                held_reason: None,
            },
            RegistrationError::CoinsLocked,
            RegistrationError::CoinsChanged,
            RegistrationError::IslockTimeout,
            RegistrationError::Recoverable { draft: s() },
            RegistrationError::AlreadyHasUsername,
            RegistrationError::IdentityFound,
            RegistrationError::IdentityOutOfReach,
            RegistrationError::IdentityUnchecked,
            RegistrationError::Unsupported,
            RegistrationError::FundedElsewhere,
            RegistrationError::FundingCancelled,
            RegistrationError::NotSynced,
            RegistrationError::FundingUnknownRecent {
                draft: s(),
                wait_secs: None,
            },
            RegistrationError::ShieldedNotReady {
                reason: ShieldedCheck::Rested,
                ready_at: None,
            },
            RegistrationError::QuoteChanged,
            RegistrationError::Refunded,
            RegistrationError::PaymentConsumed,
            RegistrationError::RegisteredElsewhere,
        ],
        RegistrationError::code,
    );
    check_domain(
        &enums,
        "NameError",
        &[
            NameError::Invalid { rules: vec![] },
            NameError::Taken,
            NameError::ContestOpen,
            NameError::Locked,
            NameError::UnavailableForInvite,
        ],
        NameError::code,
    );
    check_domain(
        &enums,
        "ContactError",
        &[
            ContactError::Ineligible {
                reason: Eligibility::NoDashPayKeys,
            },
            ContactError::AlreadyContact,
            ContactError::RequestPending,
            ContactError::IsSelf,
            ContactError::ChannelBroken,
            ContactError::PaymentLocked { txid: s() },
            ContactError::ScanExpired,
            ContactError::ScanUnverified,
            ContactError::NoUsername,
            ContactError::DetailsTooLong { bytes: 0, max: 0 },
        ],
        ContactError::code,
    );
    check_domain(
        &enums,
        "ConnectError",
        &[
            ConnectError::Network,
            ConnectError::Unsupported,
            ConnectError::Invalid,
            ConnectError::Stale,
            ConnectError::Protocol,
            ConnectError::NoIdentity,
            ConnectError::Hint,
            ConnectError::Owner,
            ConnectError::Answered,
            ConnectError::Credits {
                needed: 0,
                available: 0,
            },
            ConnectError::PlanChanged,
            ConnectError::SendFailed,
            ConnectError::Failed {
                failure: ConnectFailure::KeyConflict,
            },
        ],
        ConnectError::code,
    );
    check_domain(
        &enums,
        "InvitationError",
        &[
            InvitationError::Invalid,
            InvitationError::Claimed,
            InvitationError::Expired,
            InvitationError::AlreadyHasIdentity,
        ],
        InvitationError::code,
    );
    check_domain(
        &enums,
        "AvatarError",
        &[
            AvatarError::TooLarge,
            AvatarError::Unsupported,
            AvatarError::FetchFailed,
            AvatarError::HashMismatch,
            AvatarError::UploadUnconfigured,
        ],
        AvatarError::code,
    );
    check_domain(
        &enums,
        "CreditsError",
        &[
            CreditsError::FundingInsufficient {
                needed: 0,
                available: 0,
                held: None,
                held_reason: None,
            },
            CreditsError::BelowMinimum { min: 0, max: None },
            CreditsError::CoinsLocked,
            CreditsError::MaxHeld {
                reason: MaxHeldReason::UserLocked,
            },
            CreditsError::TopUpPending {
                txid: String::new(),
            },
            CreditsError::WithdrawalOutOfRange { min: 0, max: 0 },
            CreditsError::WithdrawalLanded {
                artifact: String::new(),
            },
            CreditsError::EarlierWithdrawalUnknown,
            CreditsError::EarlierUnknown,
            CreditsError::MovePending { id: String::new() },
            CreditsError::RecipientInvalid {
                reason: dw_engine::platform::RecipientProblem::Own,
            },
            CreditsError::SendOutOfRange { min: 0 },
            CreditsError::QuoteChanged,
            CreditsError::TipChanged,
            CreditsError::FundPending {
                txid: String::new(),
            },
            CreditsError::TooManyInputs { inputs: 0, max: 0 },
            CreditsError::CoinsChanged,
            CreditsError::MixingActive,
            CreditsError::MoveRunning,
            CreditsError::PreflightRefused,
            CreditsError::RulesUnsupported,
        ],
        CreditsError::code,
    );
    check_domain(
        &enums,
        "ShieldedError",
        &[
            ShieldedError::NotActive {
                protocol_version: 0,
                activation_version: 0,
            },
            ShieldedError::NotSynced {
                reason: ShieldedSyncWait::Account,
            },
            ShieldedError::InvalidAddress { detail: s() },
            ShieldedError::InsufficientFunds {
                needed: 0,
                available: 0,
            },
            ShieldedError::FundingInsufficient {
                needed: 0,
                available: 0,
                held: None,
                held_reason: None,
            },
            ShieldedError::BelowMinimum { min: 0, max: None },
            ShieldedError::CoinsLocked,
            ShieldedError::MaxHeld {
                reason: MaxHeldReason::UserLocked,
            },
            ShieldedError::ShieldPending { txid: s() },
            ShieldedError::EarlierStep {
                artifact: s(),
                sending: false,
            },
            ShieldedError::TooManyInputs { inputs: 0, max: 0 },
            ShieldedError::TooManyNotes {
                notes: 0,
                max: 0,
                most: 0,
            },
            ShieldedError::MoveUnderMinimum { min: 0, most: 0 },
            ShieldedError::PoolTooSmall {
                notes: 0,
                required: 0,
            },
            ShieldedError::UnrecordedSpend,
            ShieldedError::TipPending,
            ShieldedError::EarlierOpen { txid: s() },
            ShieldedError::EarlierUnconfirmed { txid: s() },
            ShieldedError::EarlierArrived { txid: s() },
            ShieldedError::EarlierUnchecked { txid: s() },
            ShieldedError::PaidSince(Box::new(FinishReview {
                txid: s(),
                delivers: None,
                paid_since: None,
                payment_plan: [0; 32],
            })),
            ShieldedError::PaidSinceUnread { txid: s() },
            ShieldedError::SpendPending,
            ShieldedError::SpendRefused,
            ShieldedError::MixingActive,
            ShieldedError::NothingToMove,
            ShieldedError::CoinsUnconfirmed { coins: 0 },
            ShieldedError::MoveRunning,
            ShieldedError::CoinsChanged,
            ShieldedError::StoreClosed {
                reason: ShieldedStoreClosed::Failed,
            },
        ],
        ShieldedError::code,
    );

    check_domain(
        &enums,
        "SignError",
        &[
            SignError::Network,
            SignError::Unsupported,
            SignError::Invalid,
            SignError::Stale,
            SignError::UnknownIdentity { identity: s() },
            SignError::WrongWallet {
                wallet_id: s(),
                wallet_name: s(),
                identity: s(),
                username: None,
            },
            SignError::NoEligibleKey,
            SignError::FeeTooHigh,
            SignError::Answered,
            SignError::Credits {
                needed: 0,
                available: 0,
            },
            SignError::BroadcastFailed,
            SignError::OutcomeUnknown,
            SignError::NothingToRetry,
            SignError::Rejected,
        ],
        SignError::code,
    );

    let mut checked = [
        "AvatarError",
        "ConnectError",
        "ContactError",
        "CreditsError",
        "IdentityError",
        "InvitationError",
        "NameError",
        "PlatformError",
        "ProfileError",
        "RegistrationError",
        "ShieldedError",
        "SignError",
    ]
    .to_vec();
    checked.sort_unstable();
    let declared: Vec<&str> = enums.keys().map(String::as_str).collect();
    assert_eq!(
        declared, checked,
        "every error enum needs a check and a §4 row"
    );
}

#[test]
fn wrapped_codes_pass_through() {
    let identity = PlatformError::from(IdentityError::KeysMissing {
        purpose: KeyPurpose::Decryption,
    });
    assert_eq!(identity.code(), "identity.keys_missing");
    assert_eq!(ContactError::from(identity).code(), "identity.keys_missing");
    let profile = PlatformError::from(ProfileError::Empty);
    assert_eq!(profile.code(), "profile.empty");

    let name = RegistrationError::from(NameError::UnavailableForInvite);
    assert_eq!(name.code(), "name.unavailable_for_invite");
    assert!(name.platform().is_none());
    let invitation = RegistrationError::from(InvitationError::Claimed);
    assert_eq!(invitation.code(), "invitation.claimed");

    // A wrapped domain's platform code has one representation.
    let flattened = RegistrationError::from(NameError::Platform(PlatformError::Timeout));
    assert!(matches!(
        flattened,
        RegistrationError::Platform(PlatformError::Timeout)
    ));
    let nested = RegistrationError::Invitation(InvitationError::Platform(PlatformError::Cancelled));
    assert_eq!(nested.platform(), Some(&PlatformError::Cancelled));
}

// ---------------------------------------------------------------------------
// Serde shape and secrets
// ---------------------------------------------------------------------------

static_assertions::assert_not_impl_any!(
    BearerSecret: serde::Serialize,
    std::fmt::Display,
    ToString,
    Clone,
    PartialEq,
    Into<String>,
    std::ops::Deref<Target = str>,
    AsRef<str>,
    AsRef<[u8]>,
    std::borrow::Borrow<str>
);
static_assertions::assert_not_impl_any!(AvatarSource: serde::Serialize, Clone);

#[test]
fn secrets_stay_out_of_debug_output_and_errors() {
    let link = "dashpay://invite?du=alice&islock=deadbeef";
    let secret =
        BearerSecret::from_utf8(zeroize::Zeroizing::new(link.as_bytes().to_vec())).unwrap();
    assert_eq!(secret.expose(), link);
    assert!(!format!("{secret:?}").contains("invite"));

    let parsed: BearerSecret = serde_json::from_str(&format!("\"{link}\"")).unwrap();
    assert_eq!(parsed.expose(), link);

    // Invalid UTF-8 is refused without quoting it.
    let bad = BearerSecret::from_utf8(zeroize::Zeroizing::new(b"sk\xff".to_vec())).unwrap_err();
    assert_eq!(
        bad,
        PlatformError::InvalidArgument {
            detail: "bearer secret is not UTF-8".into()
        }
    );

    let gravatar: AvatarSource =
        serde_json::from_str(r#"{"kind":"gravatar","email":"alice@example.com"}"#).unwrap();
    let debug = format!("{gravatar:?}");
    assert!(!debug.contains("alice"), "{debug}");
}

#[test]
fn byte_payloads_are_base64() {
    let image = AvatarImage {
        png: vec![0x89, b'P', b'N', b'G'],
        size: AvatarSize::Small,
    };
    let json = serde_json::to_value(&image).unwrap();
    assert_eq!(json["png"], "iVBORw==");
    let back: AvatarImage = serde_json::from_value(json).unwrap();
    assert_eq!(back, image);

    let file: AvatarSource =
        serde_json::from_str(r#"{"kind":"file","bytes":"iVBORw==","crop":null}"#).unwrap();
    assert!(matches!(file, AvatarSource::File { bytes, .. } if bytes == image.png));
}

// ---------------------------------------------------------------------------
// Stubs
// ---------------------------------------------------------------------------

/// The `PlatformError` inside any domain's error.
trait AsPlatform {
    fn as_platform(&self) -> Option<&PlatformError>;
}

impl AsPlatform for PlatformError {
    fn as_platform(&self) -> Option<&PlatformError> {
        Some(self)
    }
}

macro_rules! as_platform_via_accessor {
    ($($domain:ident),*) => {$(
        impl AsPlatform for $domain {
            fn as_platform(&self) -> Option<&PlatformError> {
                self.platform()
            }
        }
    )*};
}

as_platform_via_accessor!(
    RegistrationError,
    NameError,
    ContactError,
    InvitationError,
    AvatarError,
    CreditsError,
    ShieldedError,
    ConnectError
);

#[derive(Default)]
struct Calls(BTreeSet<String>);

impl Calls {
    /// Records the call a stub reported in its `NotImplemented { call }`.
    fn stub<T: std::fmt::Debug, E: AsPlatform + std::fmt::Debug>(&mut self, r: Result<T, E>) {
        let e = r.expect_err("stubs never succeed");
        let Some(PlatformError::NotImplemented { call }) = e.as_platform() else {
            panic!("not a not_implemented stub: {e:?}");
        };
        assert!(self.0.insert(call.clone()), "{call} reported twice");
    }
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

fn opts() -> SessionOptions {
    SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

#[test]
fn every_unimplemented_call_returns_not_implemented_with_its_name() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(&dir.path().join("data"));
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, opts()))
        .unwrap();
    let wallet = WalletId([7; 32]);
    let dp = session.dashpay(wallet);
    assert_eq!(dp.wallet_id(), wallet);

    let s = || "x".to_string();
    let id58 = || "11111111111111111111111111111111".to_string();
    let secret = || BearerSecret::new(s());
    let request = || RegistrationRequest {
        identity_only: false,
        label: s(),
        temporary_label: None,
        funding: RegistrationFunding::CoreBalance,
        initial_profile: None,
    };
    let edit = ProfileEdit {
        display_name: None,
        public_message: None,
        avatar: AvatarChange::Keep,
        baseline: None,
    };
    let mut c = Calls::default();
    engine.block_on(async {
        // DP5-01: the link stash; its behaviour is tested in dw-vault's
        // `vault::links` and dw-app's IPC tests. Here: refusals, no vault.
        // DP5-02's `invitation_status` is a refusal too.
        assert_eq!(
            session.stash_link(secret()).await.unwrap_err().code(),
            "invalid_argument"
        );
        assert_eq!(session.stashed_links().await, Ok(vec![]));
        assert_eq!(
            session.take_stashed_link(s()).await.unwrap_err().code(),
            "invalid_argument"
        );
        assert_eq!(
            session.forget_stashed_link(s()).await.unwrap_err().code(),
            "invalid_argument"
        );
        assert_eq!(
            session.stash_invitation(secret()).await.unwrap_err().code(),
            "invitation.invalid"
        );
        assert_eq!(session.pending_invitations().await, Ok(vec![]));
        assert_eq!(
            session.forget_invitation(s()).await.unwrap_err().code(),
            "invalid_argument"
        );
        assert_eq!(
            session.invitation_status(s()).await.unwrap_err().code(),
            "invalid_argument"
        );
        // The lease surface (E0-04.P2a) is implemented; its behaviour is
        // tested in `platform::lease`.
        assert_eq!(
            session
                .begin_flow(wallet, FlowKind::AcceptAndPay, vec![s()], None)
                .await,
            Err(PlatformError::WalletNotFound)
        );
        assert_eq!(session.end_flow(s()), Err(PlatformError::GrantInvalid));
        assert_eq!(session.leases(), Ok(vec![]));
        assert!(matches!(
            dp.dispatch_status(s()).await,
            Err(PlatformError::InvalidArgument { .. })
        ));

        // DP1-05's calls are implemented: an unknown wallet is refused.
        assert_eq!(dp.identities().unwrap_err().code(), "wallet_not_found");
        assert_eq!(
            dp.set_main_identity(s()).await.unwrap_err().code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.discover_identities(s()).await.unwrap_err().code(),
            "wallet_not_found"
        );
        // DP1-02's: the same, and the faucet is off outside developer
        // builds.
        assert_eq!(
            dp.registrations().await.unwrap_err().code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.start_registration(request(), s())
                .await
                .unwrap_err()
                .code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.start_registration_past_unknown_funding(request(), s(), vec![s()])
                .await
                .unwrap_err()
                .code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.prepare_faucet_lock(s()).await.unwrap_err().code(),
            "platform.feature_off"
        );

        assert_eq!(dp.status().unwrap_err().code(), "wallet_not_found");
        assert_eq!(dp.sync_status().unwrap_err().code(), "wallet_not_found");
        assert_eq!(
            session.protocol_compatibility().unwrap().network_version,
            None
        );
        assert!(session.protocol_compatibility().unwrap().supported_version >= 13);
        // A sync nobody started is off.
        assert_eq!(
            session.payment_sync(wallet).await.unwrap(),
            PaymentSync::Stopped
        );
        c.stub(dp.sync_now().await);
        // DP6-01's calls are implemented: an unknown wallet is refused.
        for refused in [
            dp.identity_detail(s()).await.map(drop),
            dp.refresh_identity(s()).await.map(drop),
            dp.refresh_identities().await.map(drop),
            dp.find_identity(s()).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        assert_eq!(
            dp.refresh_balance(s()).await.unwrap_err().code(),
            "wallet_not_found"
        );

        // DP1-04's: a malformed identity is refused before anything else.
        assert_eq!(
            dp.contest_status(s(), s()).await.unwrap_err().code(),
            "invalid_argument"
        );
        // DP2-03's calls are implemented: an unknown wallet is refused.
        for found in [
            dp.search_users(s(), 10).await.map(drop),
            dp.resolve_user(s()).await.map(drop),
        ] {
            assert_eq!(found.unwrap_err().code(), "wallet_not_found");
        }

        // #1386 marketplace browse: an unknown wallet is refused.
        for refused in [
            dp.refresh_usernames(id58()).await,
            dp.search_marketplace_names(s(), 10, None).await.map(drop),
            dp.marketplace_name_state(s()).await.map(drop),
            dp.marketplace_name_history(s()).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // #1608 tokens: an unknown wallet is refused.
        for refused in [
            dp.token_balances(Some(id58())).await.map(drop),
            dp.token_history(id58(), id58()).await.map(drop),
            dp.add_token(id58(), s()).await.map(drop),
            dp.remove_token(id58()).await,
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // Invalid identities, tokens, amounts and notes fail before the wallet is opened.
        let recipient = || "11111111111111111111111111111112".to_owned();
        for refused in [
            dp.token_balances(Some(s())).await.map(drop),
            dp.token_history(id58(), s()).await.map(drop),
            dp.add_token(s(), s()).await.map(drop),
            dp.cancel_add_token(s(), s()).await,
            dp.remove_token(s()).await,
            dp.token_transfer(id58(), id58(), 1, s(), None, s())
                .await
                .map(drop),
            dp.token_transfer(id58(), id58(), 1, id58(), None, s())
                .await
                .map(drop),
            dp.token_transfer(id58(), id58(), 0, recipient(), None, s())
                .await
                .map(drop),
            dp.token_transfer(id58(), id58(), 1 << 48, recipient(), None, s())
                .await
                .map(drop),
            dp.token_transfer(id58(), id58(), 1, recipient(), Some("é".repeat(1025)), s())
                .await
                .map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "invalid_argument");
        }
        // #1386 marketplace trade: a bad identity is refused before the wallet.
        for refused in [
            dp.set_name_price(s(), s(), 1, s()).await.map(drop),
            dp.delist_name(s(), s(), s()).await.map(drop),
            dp.purchase_name(s(), s(), 1, s()).await.map(drop),
            dp.transfer_name(s(), s(), s(), s()).await.map(drop),
            dp.old_identity_check(s(), BearerSecret::new(s()))
                .await
                .map(drop),
            dp.old_identity_transfer(s(), s(), s(), BearerSecret::new(s()))
                .await,
        ] {
            assert_eq!(refused.unwrap_err().code(), "invalid_argument");
        }
        let refused = dp.take_over_identity(s(), BearerSecret::new(s()), s());
        assert_eq!(refused.await.unwrap_err().code(), "invalid_argument");
        let refused = dp.takeover_check(BearerSecret::new(s())).await;
        assert_eq!(refused.unwrap_err().code(), "platform.signer_unavailable");

        // DP2-02's calls are implemented: an unknown wallet is refused.
        for refused in [
            dp.eligibility(s(), s()).await.map(drop),
            dp.send_request(s(), s(), None, None, s()).await.map(drop),
            dp.accept_request(s(), s(), s()).await.map(drop),
            dp.ignore(s(), s()).await,
            dp.unignore(s(), s()).await,
            dp.enable_dashpay_keys(s(), s()).await,
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // DP2-04's: an unknown wallet is refused.
        assert_eq!(
            (dp.set_private_details(s(), s(), PrivateDetails::default(), None))
                .await
                .unwrap_err()
                .code(),
            "wallet_not_found"
        );
        assert_eq!(dp.my_user_link(s()).unwrap_err().code(), "wallet_not_found");
        assert_eq!(
            dp.verify_scanned(secret()).await.unwrap_err().code(),
            "wallet_not_found"
        );

        // DP3-01's: an unknown wallet is refused.
        assert_eq!(
            dp.payment_lock(s(), s()).unwrap_err().code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.resolve_payment_lock(s(), s()).await.unwrap_err().code(),
            "wallet_not_found"
        );
        // DP3-02's: an unknown wallet is refused; the strip reads the
        // identity id first.
        assert_eq!(
            (dp.contact_activity(s(), s(), None, ActivityFilter::All))
                .await
                .unwrap_err()
                .code(),
            "wallet_not_found"
        );
        assert_eq!(
            dp.frequent_contacts(s(), 5).unwrap_err().code(),
            "invalid_argument"
        );
        // C5-0: an unknown wallet is refused before the source.
        assert_eq!(
            (dp.contact_pay_quote(s(), s(), 1, PaymentSource::Shielded))
                .await
                .unwrap_err()
                .code(),
            "wallet_not_found"
        );
        assert_eq!(
            (dp.contact_pay(
                s(),
                s(),
                1,
                PaymentSource::Platform,
                None,
                s(),
                false,
                None,
                Vec::new()
            ))
            .await
            .unwrap_err()
            .code(),
            "wallet_not_found"
        );

        // DP4-01's: the limits are the contract's, so they read no wallet;
        // a malformed identity is refused before the wallet is read; an
        // update refuses an unknown wallet.
        assert_eq!(dp.profile(s()).unwrap_err().code(), "invalid_argument");
        assert!(dp.profile_limits().is_ok());
        assert_eq!(
            dp.update_profile(s(), edit, s()).await.unwrap_err().code(),
            "wallet_not_found"
        );
        // DP4-02's: an unknown wallet is refused; nothing uploads until B1;
        // the pictures toggle is the network's, on until turned off.
        for refused in [
            dp.prepare_avatar(AvatarSource::Url { url: s() })
                .await
                .map(drop),
            dp.upload_avatar(s()).await.map(drop),
            dp.avatar(s(), AvatarSize::Small).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        assert_eq!(dp.avatar_upload_available(), Ok(false));
        assert_eq!(session.load_contact_pictures(), Ok(true));
        session.set_load_contact_pictures(false).await.unwrap();
        assert_eq!(session.load_contact_pictures(), Ok(false));
        session.set_load_contact_pictures(true).await.unwrap();
        assert_eq!(session.load_contact_pictures(), Ok(true));

        // DP1-06: the cost table is the network's, so it reads no wallet;
        // the others refuse an unknown one.
        assert!(dp.cost_table().is_ok());
        for refused in [
            dp.top_up_quote(s(), 1).await.map(drop),
            dp.top_up(s(), 1, s()).await.map(drop),
            dp.pending_top_ups().await.map(drop),
            dp.resume_top_up(s(), s()).await.map(drop),
            dp.resolve_top_up(s()).await.map(drop),
            dp.stuck_top_up_fundings().await.map(drop),
            // DP6-02's.
            dp.withdraw_quote(s(), WithdrawAmount::All).await.map(drop),
            dp.withdraw(s(), s(), WithdrawAmount::All, s())
                .await
                .map(drop),
            dp.withdrawals(s()).await.map(drop),
            // C6a-1's.
            dp.withdraw_to_platform_quote(s(), WithdrawAmount::All)
                .await
                .map(drop),
            dp.withdraw_to_platform(s(), s(), WithdrawAmount::All, s())
                .await
                .map(drop),
            // C3a's.
            dp.top_up_from_platform_quote(s(), WithdrawAmount::All)
                .await
                .map(drop),
            dp.top_up_from_platform(s(), WithdrawAmount::All, None, s())
                .await
                .map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        let no_receipt = dp.withdrawal_delivered(s()).await;
        assert_eq!(no_receipt.unwrap_err().code(), "invalid_argument");

        // Release 0.1 (lane E2): the Platform addresses refuse an unknown
        // wallet.
        for refused in [
            dp.platform_addresses().await.map(drop),
            dp.platform_activity().await.map(drop),
            dp.incoming_transfers().await.map(drop),
            dp.purchase_moves(s(), s()).await.map(drop),
            dp.sync_platform_addresses().await.map(drop),
            dp.move_to_core_quote(WithdrawAmount::All).await.map(drop),
            dp.move_to_core(WithdrawAmount::All, s(), None, s(), None, MovePurpose::Own)
                .await
                .map(drop),
            dp.platform_cancel_quote(s()).await.map(drop),
            dp.platform_cancel(s(), s(), s()).await.map(drop),
            dp.platform_shield_quote(WithdrawAmount::All)
                .await
                .map(drop),
            dp.platform_shield(WithdrawAmount::All, s(), None)
                .await
                .map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // 0.1 E1: shielded funds refuse an unknown wallet.
        for refused in [
            dp.shielded_status().await.map(drop),
            dp.shielded_sync_info().await.map(drop),
            dp.shielded_sync().await.map(drop),
            dp.shielded_receive_address().await.map(drop),
            dp.shielded_new_address().await.map(drop),
            dp.shield_quote(FundAmount::Duffs { duffs: 1 })
                .await
                .map(drop),
            dp.shield_payment_quote(s(), 1, None).await.map(drop),
            dp.shield_payment(s(), 1, s(), None, None, Vec::new())
                .await
                .map(drop),
            dp.earlier_payments(Some(s()), None).await.map(drop),
            dp.earlier_warned(Some(s()), None, vec![s()]).await,
            dp.answer_earlier_payment(s(), true).await.map(drop),
            dp.shield_from_core(FundAmount::Duffs { duffs: 1 }, s(), None)
                .await
                .map(drop),
            dp.resume_shield(s(), s()).await.map(drop),
            dp.shield_mixed_quote().await.map(drop),
            dp.stuck_shield_fundings().await.map(drop),
            dp.shield_mixed_coins(s()).await.map(drop),
            dp.shielded_send_quote(s(), 1).await.map(drop),
            dp.shielded_send(s(), 1, None, s(), Default::default(), None)
                .await
                .map(drop),
            dp.unshield_quote(1, None).await.map(drop),
            dp.unshield_to_core(1, None, s(), false, MovePurpose::Own, None)
                .await
                .map(drop),
            dp.unshield_to_platform_quote(1, None).await.map(drop),
            dp.unshield_to_platform(1, None, s(), false, None, None)
                .await
                .map(drop),
            dp.shielded_move_quote(ShieldedMoveTo::Core, 1)
                .await
                .map(drop),
            dp.shielded_most(ShieldedSpendKind::Core).await.map(drop),
            dp.shielded_move(
                ShieldedMoveTo::Platform,
                1,
                s(),
                false,
                None,
                MoveFor::Payment,
            )
            .await
            .map(drop),
            dp.shielded_move_finish(s(), s(), None).await.map(drop),
            dp.cancel_move_check(1).map(drop),
            dp.shielded_move_dismiss(s()).await.map(drop),
            dp.stop_purchase_moves(s(), s()).await,
            dp.shielded_moves().await.map(drop),
            dp.shielded_history(0, 10).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // 0.2 RECOVERY: unfinished transfers refuse an unknown wallet.
        for refused in [
            dp.unfinished_transfers().await.map(drop),
            dp.finish_transfer(LockKindId::Shielded, s(), 0, s())
                .await
                .map(drop),
            dp.finish_transfer(LockKindId::PlatformAddress, s(), 0, s())
                .await
                .map(drop),
            dp.recover_transfer_quote(s(), 0).await.map(drop),
            dp.recover_transfer(s(), 0, s()).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
        // 1.0 F24: App Connect refuses an unknown wallet.
        let link = || dw_uri::connect::ConnectUri {
            carrier: dw_uri::connect::Carrier::DashPayConnect,
            network: dw_uri::connect::NetworkSel::Devnet,
            request: dw_uri::connect::AppConnectRequest {
                app_eph_pub: [2; 33],
                app_id: [1; 32],
                label: s(),
                identity_hint: None,
                auth_bindings: Vec::new(),
                connection_id: None,
                enc_bindings: Vec::new(),
                renew: false,
                created_at_ms: 0,
            },
            callback: None,
        };
        let choice = || ConnectChoice {
            identity: s(),
            selection: vec![0],
            terms: ConnectTerms {
                funding_limit: 1,
                expires_at_ms: 0,
            },
        };
        for refused in [
            dp.app_connect_sheet(link()).await.map(drop),
            dp.app_connect_quote(link(), choice()).await.map(drop),
            dp.app_connect_approve(link(), choice(), s())
                .await
                .map(drop),
            dp.app_connect_retry_send(link()).await.map(drop),
            dp.app_connect_list(s()).await.map(drop),
            dp.app_connect_disconnect_quote(s(), s()).await.map(drop),
            dp.app_connect_disconnect(s(), s(), s()).await.map(drop),
        ] {
            assert_eq!(refused.unwrap_err().code(), "wallet_not_found");
        }
    });

    let mut want: BTreeSet<String> = facade_calls().into_keys().collect();
    for done in IMPLEMENTED {
        assert!(want.remove(*done), "{done} is not a facade call");
    }
    assert_eq!(c.0, want, "stubbed calls vs the facade's calls");

    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
}
