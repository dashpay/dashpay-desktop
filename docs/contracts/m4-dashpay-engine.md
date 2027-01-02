# M4 DashPay engine contract (`dw-engine` facade)

Status: **contract**, 2026-10-08 (ROADMAP E0-08). Milestone M4, DashPay (DASHPAY.md). Code: the facade files of
`rust/crates/dw-engine/src/platform/` (§0). Design background: DASHPAY §2.4 (a plain-Rust facade that the binding wraps
one to one), §3.1–§3.6. Everything in [`m1-engine.md`](m1-engine.md) §1 (conventions) still applies, with the changes
in §1 below.

The facade is plain Rust in dw-engine. `dwcli` (E0-09) and the T2/T3 suites drive it directly; E0-13 binds it for the
chosen UI stack (UniFFI `dw-ffi` or Tauri `dw-app`), with `uniffi` or `specta` derives in the binding crate only.

Every call exists now and returns `platform.not_implemented{call}` (§4), where `call` is `"DashPay.<method>"`,
`"NetworkSession.<method>"` or the free function's name. No call fakes success. Unlike the m2/m3 stubs, these do not
check the session or their arguments first: E0-08 adds no behaviour, so a stub called after `close_network` still
returns `platform.not_implemented`.

The DP tasks fill in the bodies. **They do not change a signature, a record, a trait impl or a code without updating
this file and regenerating §3 with `DW_BLESS=1` in the same change.** `rust/crates/dw-engine/tests/m4_dashpay_contract.rs`
enforces that:

- §3 is a listing generated from the source. Any difference fails and prints a line diff. To approve a change: run
  `DW_BLESS=1 cargo test -p dw-engine --test m4_dashpay_contract`, review the diff, and run again without `DW_BLESS`.
  The bless run always fails ("re-run"), and it refuses when `CI` is set.
- the facade is an explicit list of files (§0): every file of `src/platform/` is classified as facade or not, and no
  `impl DashPay` lives outside the facade files;
- every `pub` item of the facade files is re-exported from `dw_engine::platform` by name (no glob);
- every call has a §2 row whose Kind (`sync`, `async` or `free, pure`) and Errors (the first type named) match its
  signature, and every §2 row names a call. Rows are keyed by owner: `NetworkSession.x(…)` names its owner, a free
  function has Kind `free, pure`, any other row is a `DashPay` call;
- the §4 rows match each error enum's `code()`, one sample per variant in order; each code names its variant
  (`contact.self` is `IsSelf`), and every error enum in `errors.rs` has a row;
- every call not in the test's `IMPLEMENTED` list returns `platform.not_implemented` with its own name. A DP task that
  fills in a body removes the call's stub line from that test and adds the name to `IMPLEMENTED`;
- `BearerSecret` implements none of `Serialize`, `Display`, `Clone`, `PartialEq` or `Into<String>`, and
  `AvatarSource` neither `Serialize` nor `Clone` (compile-time assertions).

## 0. Object model, files and owners

```
Engine ──open_network──▶ NetworkSession ──dashpay(wallet_id)──▶ Arc<DashPay>
                                         ──stash / status / pending / forget invitation   (per network, §2.9)
                                         ──begin_flow / end_flow                          (leases, §2.11)
check_username(label)      (free function, no session)
```

`NetworkSession::dashpay(wallet_id: WalletId)` is sync and infallible: it does not check the wallet. Each call does,
once implemented (`wallet_not_found`). A `DashPay` holds its session; once implemented, its calls return
`network_not_open` after `close_network`. `DashPay` is a stateless handle, and any number may exist for one wallet:
state that outlives a call (avatar candidates, `dapk` scan proofs, read caches) lives in the session's Platform runtime
(§3.1 `mod.rs`), never in the handle.

The facade is the files of `src/platform/` listed in the table below, one per domain (DASHPAY §3.1), and the
contract test's `FACADE` list names exactly these. The other files there (`mod.rs`, `signers.rs`, `status.rs`,
DP1-01's `keys_policy.rs`, E0-05's `bringup.rs`, `runtime.rs`, `runtime_tests.rs` and `startup_status.rs`, which
run the bring-up and the loops that `startup.rs` reads, DP1-03's `names_net.rs` and `names_tests.rs`, E0-06's changeset tap `journal.rs` with `journal_tests.rs` and its trust records `provenance.rs`, DP2-01's contacts read model `contacts_model.rs` with its usernames `contact_names.rs` and `contacts_tests.rs`, DP2-03's user search, links and scans `users.rs` with `users_tests.rs`, DP2-04's private details `private_details.rs` with `private_details_tests.rs`, DP2-05's bell session tests `notifications_tests.rs`, DP1-06's cost table `credit_costs.rs`, balance refreshes `balances.rs` and top-up flow `topup.rs` with `topup_tests.rs`, DP1-04's contest watch `contest_watch.rs` with `contest_watch_tests.rs`, and DP3-02's contact payment attribution `attribution.rs` with `payments_tests.rs`, DP1-08's names checks `names_check.rs`, and DP3-04's money-move trust gate `money_gate.rs` with `money_gate_tests.rs`, and DP6-01's identity reads `identity_reads.rs` with `identity_tests.rs`, and release 0.1's protocol-version helper `protocol.rs`) are in its `NOT_FACADE` list; a new file must join one of the two lists. Each domain file
holds its records and its own `impl DashPay` block, so parallel DP tasks edit different files, and no `impl DashPay`
lives anywhere else in the crate. A record the facade returns is `pub` and re-exported by name from `mod.rs`; a helper
type is `pub(crate)`.

| File | Owner (ROADMAP) | Calls |
|---|---|---|
| `dashpay.rs` | E0-08 | `NetworkSession.dashpay`, `wallet_id`; `BearerSecret` |
| `startup.rs` | E0-05 bring-up; 1.0 C2 | `status`, `sync_status`, `sync_now`, `NetworkSession.protocol_compatibility` |
| `identity.rs` | DP1-01, DP1-05, DP6-01 | `identities`, `set_main_identity`, `identity_detail`, `refresh_identity`, `refresh_identities`, `find_identity`, `refresh_balance`, `discover_identities` |
| `registration.rs` | DP1-02 | `registration_quote`, `registration_resume_grant`, `start_registration`, `start_registration_past_unknown_funding`, `registrations`, `resume_registration`, `discard_registration`, `finish_asset_locks`, `prepare_faucet_lock` |
| `names.rs` | DP1-03, DP1-04, DP2-03 | `check_username`, `name_availability`, `register_name`, `set_main_name`, `main_name`, `contest_status`, `search_users`, `resolve_user` |
| `contacts.rs` | DP2-01…DP2-04 | `contacts`, `contact`, `pending_setup_count`, `eligibility`, `send_request`, `accept_request`, `ignore`, `unignore`, `set_private_details`, `enable_dashpay_keys`, `my_user_link`, `verify_scanned` |
| `payments.rs` | DP3-01, DP3-02 | `payment_lock`, `resolve_payment_lock`, `contact_activity`, `frequent_contacts` |
| `notifications.rs` | DP2-05 | `events`, `unread_count`, `mark_read` |
| `profile.rs` | DP4-01, DP4-02 | `profile`, `profile_limits`, `prepare_avatar`, `avatar_upload_available`, `upload_avatar`, `update_profile`, `avatar`, `NetworkSession.load_contact_pictures`, `set_load_contact_pictures` |
| `takeover.rs` | one step from another app | `takeover_check`, `take_over_identity` |
| `tips.rs` | DashPay tips | `tip_addresses`, `update_tip_address`, `preview_tip_address` |
| `credits.rs` | DP1-06, DP6-02, C6a-1 | `cost_table`, `top_up_quote`, `top_up`, `pending_top_ups`, `stuck_top_up_fundings`, `resume_top_up`, `resolve_top_up`, `withdraw_quote`, `withdraw`, `withdrawals`, `withdraw_to_platform_quote`, `withdraw_to_platform`, `top_up_from_platform_quote`, `top_up_from_platform`, `withdrawal_delivered` |
| `payment_sync.rs` | payments that move Dash first | `NetworkSession.payment_sync`, `payment_waits`, `hold_sync`; `MoveFor`, `MovePurpose`, `PaymentSync`, `ReviewedMove`, `Waiting` |
| `platform_addresses.rs` | release 0.1, lane E2; 0.2 X1b | `platform_addresses`, `platform_activity`, `sync_platform_addresses`, `move_to_core_quote`, `move_to_core`, `platform_receive_address`, `platform_send_quote`, `platform_send`, `platform_cancel_quote`, `platform_cancel`, `platform_fund_quote`, `platform_fund`, `pending_platform_funds`, `resume_platform_fund` |
| `incoming.rs` | money in flight between own balances | `incoming_transfers`, `purchase_moves`; `IncomingTransfer`, `Pool`, `PurchaseIntent`, `PurchaseMove` |
| `invitations.rs` | DP5-01, DP5-02 | `NetworkSession.stash_link`, `stashed_links`, `take_stashed_link`, `forget_stashed_link`, `stash_invitation`, `invitation_status`, `pending_invitations`, `forget_invitation` |
| `flows.rs` | E0-04 (design rev2 §16, §7) | `NetworkSession.begin_flow`, `end_flow`, `leases`, `grant_request`, `dispatch_status` |
| `shielded.rs` | 0.1 E1 (RELEASE-PLAN §1 "Shielded") | `shielded_status`, `shielded_sync_info`, `shielded_sync`, `shielded_receive_address`, `shielded_fundraising`, `reveal_shielded_viewing_key`, `shielded_new_address`, `shield_quote`, `shield_from_core`, `resume_shield`, `shield_mixed_quote`, `stuck_shield_fundings`, `shield_mixed_coins`, `shielded_send_quote`, `shielded_send`, `unshield_quote`, `unshield_to_core`, `unshield_to_platform_quote`, `unshield_to_platform`, `shielded_move_quote`, `shielded_most`, `shielded_move`, `shielded_move_finish`, `shielded_move_dismiss`, `stop_purchase_moves`, `shielded_moves`, `shielded_history` |
| `unfinished.rs` | 0.2 RECOVERY | `unfinished_transfers`, `finish_transfer`, `recover_transfer_quote`, `recover_transfer` |
| `app_connect.rs` | 1.0 F24 | `app_connect_sheet`, `app_connect_quote`, `app_connect_approve`, `app_connect_retry_send`, `app_connect_list`, `app_connect_disconnect_quote`, `app_connect_disconnect` |
| `app_sign.rs`, `app_sign_describe.rs`, `app_sign_system.rs`, `app_sign_tokens.rs` | DIP pasta-app-connect | `app_sign_sheet`, `app_sign_approve`, `app_sign_retry_broadcast`, `app_sign_forget`; `SignSheet`, `SignDone`, `SignKeyInfo`, `SignField`, `SignItem`, `SignWarning` |
| `errors.rs` | E0-05 (the mapping, §6) and each domain's owner | the error enums of §4 |

## 1. Conventions (changes to m1-engine.md §1)

| Topic | Rule |
|---|---|
| Ids | Wallet: `WalletId` (the facade is bound to one wallet). Identities and contacts: Base58 `String`. Txids: lower-case hex. Drafts, candidates, scans, faucet keys, invitation links, activity cursors: opaque `String` ids the engine issued, each 1–64 characters of `[0-9a-z_-]` (`dwcli dashpay session` checks them by that form), as is the `<id>` of a funding step id (`registration/<id>/funding`, `topup/<id>/funding`). |
| Amounts | Duffs and credits are `u64`; the field name or doc says which. |
| Every call returns `Result` | Including the in-memory reads DASHPAY §3.6 sketched without one (`status`, `identities`, `contacts`, …) and `check_username`. A stub has to return `platform.not_implemented`, and the finished reads need `network_not_open` and `wallet_not_found`. |
| Sync and async | A sync call reads in-memory state only (m1 rule 3): no SQLite on the caller's thread. An async call touches the network or persistence; once implemented it runs on the engine runtime (`NetworkSession::on_runtime`), so any executor may poll it. The sync reads are served from caches their owners keep in the session's Platform runtime, filled at bring-up and refreshed on each `Platform` signal: the status snapshot (`status`, `sync_status`; E0-05), the identity list with the main identity (`identities`, `profile`; DP1-05), the contacts read model (`contacts`, `contact`, `pending_setup_count`, `frequent_contacts`, `my_user_link`; DP2-01), the payment locks (`payment_lock`; DP3-01), the unread counts (`unread_count`; DP2-05, kept by the changeset tap, which recounts after each journal write) the static tables (`profile_limits`, `cost_table`, `avatar_upload_available`) and the "Load contact pictures" toggle (`load_contact_pictures`; DP4-02). The contacts read model (DP2-01) reads the library's memory on each call instead, under a non-blocking read lock, and keeps the result as a snapshot that answers only while a writer holds that lock (§2.4). Paged or unbounded reads (`events`, `registrations`) are async. |
| Static tables before Platform answers | `profile_limits` reads the DashPay contract the library bundles (25 / 140 at the pin; the built-in 25 / 140 only if it lacked a `maxLength`, §7 item 50); `cost_table` prices the SDK's current protocol version (the version the session starts at until Platform's proved metadata raises it). Neither waits for the network. |
| Grants and leases | `grant: String` is either a grant id from `Vault.authorize` or a lease id from `NetworkSession.begin_flow` (§2.11). The purposes, caps and budgets are E0-04's (DASHPAY §2.6). A flow that spans calls ("Accept and pay": `accept_request`, then the payment's `TxDraft.prepare`, §2.3) redeems its grants once with `begin_flow`, from one credential prompt, and passes the lease id to each call, so the 120 s grant lifetime cannot run out between them; `end_flow` releases it. **A lease id is accepted only by a call of the lease's own wallet, and only for a purpose the lease carries**: another wallet's lease is `platform.grant_invalid`, and a lease without the purpose the call needs (a `ProfileEdit` lease passed to `top_up`) is `platform.needs_grant{purpose}`; a write that names the flows whose leases it takes refuses a lease of another flow with `platform.grant_invalid` (§7 item 41, E0-04 amendment 3). The idle reaper ends a vault-key lease after **10 minutes** with no call, no permit and no running flow task; an own-key lease's key is dropped at its `key_until` (the flow then needs a grant again), so a host that abandons a sheet leaks nothing. Every write's quote says what to authorize (`grant: GrantRequest`, or `grant_request(identity, action)`), and the engine charges no more than it quoted. Where Platform meters the fee against its state (IdentityUpdate, `contactRequest`), the quote is a bound and the charge is measured afterwards (DEC-195, §7 item 41). |
| Records | Derive `serde` `Serialize` and `Deserialize`, plus `Debug`, `Clone` and `PartialEq`. The exceptions are inputs that carry private data, which derive `Deserialize` only: `AvatarSource` (the Gravatar e-mail). Enums with data are internally tagged with `kind` and snake-case names; unit enums serialize as snake-case strings. Byte payloads (`AvatarSource::File.bytes`, `AvatarImage.png`) serialize as standard base64 strings, never as number arrays. |
| Errors | One enum per domain, with `code()` returning a stable string (§4), and `platform()` returning the wrapped `PlatformError`, if any. `Display` is diagnostic detail for logs. Each domain wraps `PlatformError` in a `Platform` variant, so `platform.*`, `identity.*` and the common codes reach the host from any call. |
| Secrets | See below. |

**Secrets.** Bearer credentials come in as `BearerSecret` (DASHPAY §3.8): links (`stash_link`, `stash_invitation`;
`take_stashed_link` hands a payment or contact link back as one) and scanned payloads that may carry a `dapk` (`verify_scanned`). The faucet path carries no secret at all (§5).

- `BearerSecret` deserializes from a JSON string and never serializes. It has no `Display`, `Clone`, `PartialEq` or
  conversion back to `String`; its `Debug` prints `BearerSecret(..)`; it is zeroed on drop; `expose()` reads it in the
  engine.
- **Bindings take secrets as bytes**, as m1's "Secrets in" rule says, because a Swift or JS `String` cannot be zeroed.
  E0-13 binds `BearerSecret` as a custom type over `Vec<u8>` built with `BearerSecret::from_utf8(Zeroizing<Vec<u8>>)`,
  never as a host string, and no binding returns one. Residual risk, as in m1: the IPC or JSON payload that carried
  the bytes is not zeroed.
- **No error `detail` and no `Display` may quote a `BearerSecret` input or any part of it.** A link parser reports
  "malformed invitation link", never the link. `from_utf8` already refuses invalid UTF-8 without quoting it.
- **`dwcli` reads bearer inputs from stdin or a file, never from argv** (argv is visible in `/proc/*/cmdline` and in
  shell history). E0-09 follows this for `invite claim` and for scans.
- `AvatarSource`'s `Debug` hides the Gravatar e-mail and prints only the byte count of a file.

**`dwcli` output (E0-09).** The DashPay commands (`dashpay`, `identity`, `name`, `contact`, `pay-contact`, `profile`,
`invite`; `rust/bin/dwcli/src/dashpay.rs`) call this facade only and print one JSON line: `{"ok":true,"result":…}`
with the record in its serde form (§1 "Records"), or `{"ok":false,"error":{"code","message","params"}}` with exit
status 1.

- `code` is the §4 code, or m1's for dwcli's own vault unlock, grants and wallet lookup. `message` is its `Display`
  text, and `params` holds the code's parameters by name, such as `call` for `platform.not_implemented`. A failure
  before the command runs (the passphrase file, the data root, opening the network) is code `setup`.
- A write asks for its grant as a host does: a `PlatformOp` capped by its quote's or `grant_request`'s `GrantRequest`,
  from `Vault.authorize` (`--max-duffs`/`--max-credits` for `identity resume`, `finish-asset-locks` and `faucet-key`,
  which have no quote). It prints the request with the outcome: `{"quote"|"grant", "outcome"}`. Registration prints `draft` instead of `outcome`.
- `pay-contact` (DP3-01) builds a `TxDraft` with the contact as its recipient (§6), estimates it, asks for a `Payment`
  grant of the amount plus the estimated fee (the amount alone with `--subtract-fee`), prepares and broadcasts. It
  prints `{"grant", "txid", "address", "sent", "fee", "debit"}`, `grant` null. `--accept` is "Accept and pay": one
  `Vault.authorize_set` (one credential) for a `PlatformOp` capped by `grant_request(AcceptRequest)` and the `Payment`,
  one `AcceptAndPay` lease, `accept_request`, then the payment under the same lease; `grant` is the request.
- State kept per session (scan ids, avatar candidates, leases, a running registration, dispatch tombstones) dies with
  a one-shot process. `dwcli dashpay session` keeps one engine and runs one request per stdin line,
  `{"args":[…],"input":…,"id":…}`, where `input` is the bearer input and `id` a string or an integer. It answers each
  line in order with that command's line plus `id` (none for a line that is not a JSON object), refuses nesting and a
  request's own `--spv`, and ends with `{"ok":true,"result":{"requests":N}}`, exit status 0, whatever the requests
  returned. A line holds at most 64 KiB before its LF or CR LF.
- Session lines are read and parsed into zeroizing buffers only, `id` included: an accepted request's `id` is written
  from that buffer into its answer. Integers follow JSON's grammar (no leading zero). Before clap sees `args`, each
  token is checked against the command grammar in place: a subcommand of the command reached so far, one of its
  options (`--name`, `--name value`, `--name=value`; a separate value never starts with `-`), or a value of the
  type its option or the next positional takes. The types are a wallet id (64 lower-case hex), an identity or
  contact id (Base58 of 32 bytes), an engine-issued id (drafts, invitation links, faucet keys, activity cursors:
  1–64 of `[0-9a-z_-]`), a `dispatch-status` artifact (64 lower-case hex, or `registration/<id>/funding` or
  `topup/<id>/funding`), a Dash address (26–35 Base58 characters), a decimal integer, an enum's serde name, a DPNS
  label (3–63 of `[A-Za-z0-9-]`, no edge hyphen; `name search` takes 1–63 of those characters, and
  `name resolve` a label with `.dash` or without), an `http(s)://` URL (up to 2048 printable ASCII characters), a
  path (1–4096 of `[A-Za-z0-9._/ +@,~-]`), and free text. `name check` takes free text, so that it reports the
  rules a bad label breaks. Anything else (an unknown option or command, a surplus
  value, a value of the wrong form) refuses the request by its position. No refusal quotes the line or its `args`.
- **Every `args` value is public by contract; a credential travels only in `input`.** clap copies the values it
  parses without wiping them, and no form check can tell a key from an id of the same shape. Free text is
  `--display-name`, `--alias`, `--text` and `name check`'s label (up to 256 bytes each) and `--public-message` and
  `--note` (up to 1024 bytes each), with no control characters but LF and tab. Free text, a URL or a path that looks
  like a bearer input (`dashpay://invite`, `dapk=`, `dash:?`, an invitation link's host, `pk=` or `assetlocktx=`)
  is refused anyway, as a diagnostic.
- A panic answers with `internal` ("the outcome is unknown": a write may or may not have gone through; check before
  retrying), and the panic hook prints only its location. A panic in an engine task counts the same: the engine's
  error for it is `internal` with the detail `engine task panicked (message withheld)` (`dw_engine::TASK_PANICKED`),
  never the panic's message. A facade error for a panicking engine task is `internal` with the detail
  `TASK_PANICKED`, and counts the same. In one-shot mode the panic is the command's one line, with exit status 1. In
  a session the panic answers the request, then a health probe runs: the session must be open, the vault must answer
  without panicking, the wallet list without an error, and the engine runtime must run a task, all within 10 s. The
  session goes on if the probe passes; otherwise it ends with `session_poisoned` as its last line.
- **How dwcli ends the engine (DEC-110).** Any panic in any engine task marks the engine poisoned for the process
  (`dw_engine::engine_poisoned`), whatever became of the task's result. Before stopping SPV (`--spv`) or shutting the
  engine down, dwcli probes a poisoned engine as above. Every SPV stop and the engine's shutdown run under a deadline:
  `--shutdown-timeout SECS` (or `DWCLI_SHUTDOWN_TIMEOUT`), 10 s by default; a thread the deadline needs that the OS
  will not start counts as a missed deadline (DEC-118). A failed probe, a missed deadline or a poisoned session
  abandons the engine: dwcli neither stops SPV nor shuts the engine down (either may never finish), wipes the
  passphrase it read, then writes the lines it owes and exits with status 1, whatever the command's own result; stderr
  says why. The command's line is unchanged: a write that went through still reads `ok: true`. The engine is never
  dropped on dwcli's own thread (its drop may wait for wedged workers); it and the key material it holds are left to
  the OS. The last lines are written best effort: a failed write or flush (a closed pipe, a full disk) changes neither
  the exit status nor the skipped shutdown. A healthy shutdown takes well under the deadline, and its exit status is
  the command's.
- **A withdrawal that went through is answered before the shutdown.** `identity withdraw` writes and flushes its line
  while the engine still runs, then tells the engine, under the same deadline, that its answer is out; a line that
  could not be written is not told, and the next start says `credits.withdrawal_landed`. Once its line says `ok: true`
  the exit status is 0 also where the engine is abandoned afterwards, so that no script takes it for not sent. Every
  other command's line comes after the shutdown. A session whose engine could not be told in time ends there with
  `session_poisoned`: that answer stands, and no further request is read.
- **Callers must drain stdout.** As any CLI, dwcli blocks on a write to a stdout that is full and that nobody reads,
  its last lines included, and does not exit until the write goes through or fails (DEC-106). A DashPay command wipes
  the passphrase dwcli read before its last line, healthy or abandoned, so a blocked write holds no copy of it. A
  panic on dwcli's own thread is answered (`internal`) and the engine still ends through the shutdown and its deadline
  above.
- **Follow-ups (Opus-high review of E0-09).** (F3) A session probes the engine only after a request whose error is a
  panic (`TASK_PANICKED`); an engine-task panic that surfaces as another error, or in a task nobody awaits, sets the
  poison flag but is probed only at the session's end. A later round may snapshot the flag around each request and
  probe when it flips. (F4) `--passphrase-file` naming a pipe (`/dev/stdin`, `<(…)`) is read through `std::fs::read`,
  whose probe and growth leave unwiped copies; read it into a capped zeroizing buffer as bearer inputs are.
- `--no-platform` (a chain with no Platform) refuses every DashPay command, a session included, with
  `platform.feature_off{feature: "platform"}` before anything is opened.
- Arguments clap refuses exit with status 2 and no JSON line. stderr names the error kind, the arguments involved where
  clap names them, and the usage, never a refused value. `setup` replaces the code of what failed before the command
  ran (a storage error opening the network, for example); `message` says which.

## 2. Calls

Every call's status today: **stub**, except §2.10, BL-153's `status` (§2.1), DP6-01's `identity_detail`, `refresh_identity`, `refresh_identities` and `find_identity` (§2.1), DP1-05's `identities`, `set_main_identity` and
`discover_identities` (§2.1), DP1-03's names calls in §2.3 (`check_username`, `name_availability`,
`register_name`, `set_main_name`, `main_name`), DP2-01's contacts read model in §2.4 (`contacts`, `contact`,
`pending_setup_count`), and DP2-03's user search, links and scans (`search_users` and `resolve_user` in §2.3,
`my_user_link` and `verify_scanned` in §2.4), DP1-02's registration calls in §2.2, and DP1-06's `refresh_balance` (§2.1) and credits calls in §2.8, with DP1-10's `stuck_top_up_fundings` and DP6-02's withdrawals. Each row says whether its call is implemented. Kind is `sync`, `async` or `free, pure` (§1).

### 2.1 Status and identity

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `status()` | sync | The banner state (F1) shared by the Home card, the chip and the Contacts empty state: `NoIdentity{reason}`, `Registering{draft}`, `ContestPending{identity, label, ends_at, others}` (`others`: its further open contests), `Ready{main}`, `StartupIncomplete{startup}`. Reads memory and app.sqlite only, never Platform, so it answers offline; the rules are item 49. `StartupIncomplete` only while no identity is on file. Changes are signalled as `Platform{Startup}` (bring-up, `set_main_identity`), `Platform{Registration}`, `Platform{Identities}`, `Platform{Names}`; `WaitingForSync` ends with sync, which has its own events. **Implemented (BL-153).** | `PlatformError` |
| `sync_status()` | sync | Tools ▸ Information's DashPay card (F23): startup status, last pass, pending contact crypto, loops, quorum source, `platform_enabled` and `addresses` (the wallet's last Platform-address pass, `AddressSync`). **works** (E0-10b): `last_pass` is `None` until sync passes report one. | `PlatformError` |
| `NetworkSession.protocol_compatibility()` | sync | Platform protocol compatibility of the open network (1.0 C2): `ProtocolCompatibility{network_version, supported_version}`. `supported_version` is `PlatformVersion::latest().protocol_version` (highest version this build knows); `network_version` is the highest active version proved on this session under SPV-verified quorum keys only (`ExtendedEpochInfo::fetch_current`'s unclamped epoch version, when every quorum key its proofs used was SPV-verified; #855): a version proved under a key the trusted service served (Degraded mode), or ratcheted by another response's metadata, is logged and never reported, so it neither shows the upgrade notice nor makes a pre-check refusal `credits.rules_unsupported`. `None` before such a read has answered or with `no_platform`. Refreshed in the background when the Platform loops start and every 60 s while SPV runs, and whenever `refresh_protocol_version` runs (invitations, shielded pool, platform fund); never blocks any action (`refresh_protocol_version` stays clamped at `<= supported_version`). Signalled on each loaded wallet's `Platform{Startup}` when `network_version` advances. **Implemented (1.0 C2).** | `PlatformError` |
| `NetworkSession.payment_sync(wallet)` | async | Whether a payment of the wallet that waits for Dash on its way can start now (§7 item 117): `PaymentSync` `Ready`, `Starting`, `Checking`, `Stopped`, `Rescanning`, `RescanInterrupted`, `RescanFirst` or `OnHold`. It comes with no event: a host asks while a review waits for it. | `EngineError` |
| `NetworkSession.payment_waits(wallet, what)` | async | `what` (a draft, or Send's payment in two steps) waits from here on for Dash on its way (§7 item 118); refused as its move would be. | `PlatformError` |
| `NetworkSession.payment_waits_no_more(what)` | sync | `what` is sent, or is not going to be. | — |
| `NetworkSession.no_draft_waits()` | sync | The page went: no payment signed from a draft waits any more. | — |
| `NetworkSession.payment_is_waiting()` | sync | Whether a payment waits, or is being handed to the network. From memory. | — |
| `NetworkSession.hold_sync(busy)` | async | Stops SPV for a host that waits for a connection that costs nothing, or answers `false` while a payment waits or `busy` says so (§7 item 118). | `EngineError` |
| `NetworkSession.set_sync_on_hold(on)` | sync | Sets or ends the hold alone; it starts and stops nothing. | — |
| `sync_now()` | async | Runs one DashPay pass now and reports it. | `PlatformError` |
| `identities()` | sync | The wallet's identities by index: names (the library's order), main name, credit balance (`None` = unknown) with `balance_as_of` (the Platform block time, ms, of the balance shown, once a refresh read it) and `balance_stale` (it may be behind: spent by a write since its refresh, or neither refreshed by this process nor stored by Platform in the last ten minutes; the engine refreshes it in the background and sends `Platform{Identities}` when the flag may have changed, §7 item 44), and its `credit_level` against the cost table (`None` while the balance is unknown; DP1-06), whether the DashPay keys 4–5 exist, profile. `is_main` marks the `dp_main_identity` choice while the wallet still has that identity, else the lowest index. `names` and `main_name` are as `main_name(identity)` (§2.3) has them: names the identity owns by Platform's evidence (not a label in a contest or one whose write may be in flight), and its pick while owned, else the temporary or won contested name, else the name acquired first; `None` while it owns none. Read from the library's memory, or the last snapshot while a sync pass writes it; which names show comes from the app database's main-name rows, read in one statement on each call (a failed read fails the call), never from a cache. From the live list, a label whose write may be in flight or that Platform refused is hidden. From the older snapshot, `names` is empty, `main_name` is `None` and `names_updating` is `true` (show "updating", not "no name"); the other fields still come from it. `names_updating` is `false` on a live read. `names_check` (item 51) is `Pending` or `Failed` while `main_name` is `None` and Platform has not said this session that the identity owns no name: it may still own one. **Implemented (DP1-05).** | `PlatformError` |
| `set_main_identity(identity)` | async | Writes `dp_main_identity`; one of the wallet's identities, else `identity.not_found`. Signalled `Platform{Identities}` and `Platform{Startup}` (the list's `is_main`, `status`'s main; DP6-01). **Implemented (DP1-05).** | `PlatformError` (`identity.not_found`) |
| `identity_detail(identity)` | async | The `identities()` summary of one of the wallet's identities plus its revision and public keys (by key id: purpose, security level, type, read-only, `disabled_at`, contract bounds), from the library's memory after its read lock, never the snapshot. Not the wallet's: `identity.not_found`; malformed: `invalid_argument`. **Implemented (DP6-01).** | `PlatformError` (`identity.not_found`) |
| `refresh_identity(identity)` | async | Under the identity's write lock, fetches it from Platform (proved) and folds Platform's keys and revision into the library's copy (stored; a key upserted by id keeps its derivation breadcrumb), only from an answer whose revision is not below the library's; the balance is then refreshed as `refresh_balance` does, never taken from the fetched identity. The keys are stored first and the revision last: a failed store is `storage` and leaves the old revision, so the next refresh folds the answer again. Returns `identity_detail`. Not the wallet's, or not on Platform: `identity.not_found`; proof and trust refusals as their `platform.*` codes. Needs no key. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. **Implemented (DP6-01).** | `PlatformError` (`identity.not_found`) |
| `refresh_identities()` | async | `refresh_identity` for each of the wallet's identities in index order, one at a time: `IdentityRefresh{identity, failure_code}` each, `failure_code` the code of a failed one. Fails as a whole for `network_not_open` and `wallet_not_found`, also when the wallet goes mid-run. **Implemented (DP6-01).** | `PlatformError` |
| `find_identity(query)` | async | Read-only lookup (DP6-01's "find"): `query` trimmed, a Base58 identity id, or a DPNS name (`alice`, `alice.dash`, any case) resolved through its domain's `records.identity`; neither form: `invalid_argument`. `None` when Platform has no such name or identity. `FoundIdentity{identity, found_by: Id \| Name{label}, names, balance, revision, public_keys, own, unverified}`: `names` the labels (as spelled, at most 10) of the domains whose `records.identity` it is, empty when that read fails; `own` whether it is one of this wallet's; `unverified` as §5, the names shown counting with the identity's own lookups. Adds nothing to the library and records nothing as verified. Needs no key. Ends within 30 s (`READ_BUDGET`), else `platform.timeout`: the wait ends from outside the read, so a proof waiting for SPV cannot hold it. A proof's wait for SPV to verify its quorum ends at 10 s (`INTERACTIVE_QUORUM_WAIT`), also `platform.timeout`. **Implemented (DP6-01).** | `PlatformError` |
| `refresh_balance(identity)` | async | Fetches the credit balance, proved, and stores it with its block time (an older answer never overwrites a newer one), so `identities()` shows it; a spend marked before stays `balance_stale` until a balance of the spend's end or later is read (§7 item 44); `None` = not found on Platform yet. Needs no key: works with the vault locked. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. **Implemented (DP1-06).** | `PlatformError` (`identity.not_found`) |
| `discover_identities(grant)` | async | Same-seed discovery (DP1-05) past the highest identity index on file; returns the number of identities it stored. What it finds then gets the rest of a recovery in the background: a bring-up of the wallet (DashPay pass, contact accounts) and a names pass, at once while SPV runs, otherwise at the next start. The next start's bring-up looks again, in spite of Platform's earlier proof that the seed owns none (DP6-01's "Find my identities"; its lookup of any identity is `find_identity`); that proof, and the status it gives, stay until an identity is found. Every index but 0 that an earlier scan left unanswered is asked again beside this one (a bring-up's scan covers 0). `grant` is an `IdentityScan` grant id only (E0-04 §3.2); a lease id there is `platform.grant_invalid`. A grant confirmed with the passphrase on a locked or mixing-only vault scans through its key hold (E0-04 §3.5). A vault lock during the scan is `platform.cancelled`, as is the wallet's removal, unload or a failed restore's rollback, which waits for the call to end and admits no new one until it is done; identities the scan stored before a lock or an error still get their bring-up and names pass; running out of time with nothing stored is `platform.timeout`. **Implemented (DP1-05).** | `PlatformError` |

### 2.2 Registration (DASHPAY §3.4)

`identity_only` defaults to false. Set it only for a first wallet-derived identity with an empty
`label`, no `temporary_label` or `initial_profile`, and Core, Shielded or Platform-address funding.
The usual funding checks, grants and network gates apply. No name is priced or submitted. After
identity creation the persisted empty-label draft can finish without DPNS, including on resume.
`RegistrationStatus.identity_only` also covers a recovered asset lock once it has a registration
row: it resumes with its existing payment and no name to register. An orphan funding step without
a row also has an empty label but is not resumable and reports `identity_only: false`.
A wallet that already has an identity cannot start a new identity-only registration.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `registration_quote(req)` | async | The real costs for `req`: contested, lock, fee, total, credits left, what the funding can spend now (`available_duffs`, item 52), and the `grant` to ask for (`max_duffs` and `max_credits`). Refuses a bad label (`name.*`) and bad invitation funding (`invitation.*`, `name.unavailable_for_invite`) before any prompt. A `Shielded` request's quote also carries `readiness`, and ignores the request's `denomination` (§7 item 94); while `spends_available` is false it is `platform.unavailable` (§7 item 114). A `PlatformAddresses` request's quote carries `platform`, from one proved read of the Platform addresses, and ignores the request's numbers; on mainnet it is `platform.feature_off{feature: "platform_registration"}` (§7 item 97). From the Platform addresses or the Shielded balance the grant's `max_credits` is the funding alone (`platform.debit_credits`, the funding and the create's fee bound; the denomination): the new identity pays the names and the profile out of it, and the run draws them on the create's charge once the identity exists (#2276). `writes_credits` is what those writes take. In a wallet with no identity a quote also starts the search a start waits for (next row), unless one runs or answered lately. | `RegistrationError` |
| `start_registration(req, grant)` | async | Persists a `Draft` row and runs the state machine; returns the draft id. `req.funding` is stored as DP1-02's versioned `funding` encoding (§3.4 "Registration rows"), not as this record's serde form. Before anything is written, and again before the row pays, Platform is asked for the identity of every registration lock of the phrase that no row and no step of this install accounts for (another app's, or an earlier install's). In a wallet with no identity the phrase's identities are also searched for, since one made from an invitation or a Platform balance leaves no lock here: `registration_quote` starts that search in the background, a start waits for it, and its answer serves for 10 minutes. A search that finds none leaves the wallet's status as it was. Before masternode sync none runs: the row is written and waits, and searches before it pays. One the wallet didn't know is stored and the start is `registration.identity_found` (`invitation.already_has_identity` for a claim; a row that finds it fails with the same code for good). One that exists and that the search can't reach stops the start, or the row, once a session with `registration.identity_out_of_reach`; asked for again, it goes on. One another device registered with this wallet's Shielded notes, and that searches missed (item 114), refuses every start, and fails a row for good, with `registration.registered_elsewhere` until a search finds it. An identity made elsewhere that the wallet already holds stops one start a session with `registration.identity_found` too, also right after a look found it: a bring-up may have found it after the user chose to register. With no answer, or no search because the vault needs the user, nothing is paid: `registration.identity_unchecked` or `platform.signer_unavailable`, and a row waits. A contested name's vote is asked about too, before anything is written and again before the row pays, whatever pays: a vote that takes no new contenders, or stops taking them within an hour on mainnet or 10 minutes on a test network (paying comes first and takes time), is `name.contest_open`; a locked or taken name `name.locked` or `name.taken`; a vote past its end and not settled yet is closed too; a vote state or end that could not be read is `platform.unavailable`. The row fails with the first three for good, nothing paid, and waits while Platform does not say. An existing identity already in the contest passes. A row whose payment may be out never asks: its name step has until the deadline itself. The deadline is read by the network's time, the block's the contenders were read at; before a payment also by this machine's clock, the later counting, so a wrong clock can only refuse. An `initial_profile` avatar must already have a URL (§5); registration never uploads. `FaucetAssetLock` is refused with `platform.feature_off{feature: "faucet"}` outside developer builds. `Shielded` is checked again before anything is written and refused (§7 item 94): a readiness check that does not hold is `registration.shielded_not_ready{reason, ready_at}` (no override), another denomination than the quote's is `registration.quote_changed`, and a ready one writes the row, whose funding step creates the identity from the pool (§7 item 114); while `spends_available` is false the start is `platform.unavailable` before the grant or the fallback is touched. `PlatformAddresses` is planned again before anything is written: other numbers than the plan's are `registration.quote_changed`; the quoted ones write the row, whose funding step plans, records, signs and settles the create (§7 items 97 and 98; on mainnet `platform.feature_off{feature: "platform_registration"}` before anything is read or written). | `RegistrationError` |
| `start_registration_past_unknown_funding(req, grant, past)` | async | `start_registration` past earlier registrations whose funding is unknown (DEC-197, "In progress" below). `past` names each blocker the user confirmed, as `registration.in_progress` names it. Call it only after the user confirmed the wedge copy. A named blocker passes only if every funding step it waits on is wedged; anything else still returns `registration.in_progress`. SPV must be synced (`registration.not_synced`), and each passed step's funding must have been released at least an hour ago (`registration.funding_unknown_recent { draft, wait_secs }`). A malformed name is `invalid_argument`; a well-formed one that blocks nothing is ignored. | `RegistrationError` |
| `registrations()` | async | Every `dp_registration` row of the wallet, with what each waits for (§5), and, read-only, every outstanding funding step whose row is gone (draft `registration/<n>/funding`; §2.2 "The registration ledger"). In a wallet with no identity, a registration lock a restore found gets its row (`identity_only`, waiting for `authorize`) once Platform's proved state shows it unused. An unnamed row an earlier version made for a registration lock no identity can be made from (below) is removed: after a bring-up or an unlock, and by `start_registration` and `finish_asset_locks`. | `RegistrationError` |
| `registration_resume_grant(draft)` | async | Resumes an invitation claim, an existing identity's registration, or a Platform- or Shielded-funded registration. The grant carries no duffs and prices the remaining steps from the row: identity creation where applicable, both names before the name step settles, a pending profile, and an inviter's pending contact request. A Platform- or Shielded-funded row whose identity is still to be created asks for its create alone (the funding and fee reserve it stored, or its denomination), which pays its names and profile (#2276). A claim never reads `invitation_status`, which reads `Claimed` once the row's own claim landed. A Core-funded row is `invalid_argument`. | `RegistrationError` |
| `resume_registration(draft, grant)` | async | Advances a parked flow; it acts on any state (§4.1). `grant` is required exactly when the row's `waiting` is `Unlock` or `Authorize`, and ignored otherwise. | `RegistrationError` |
| `discard_registration(draft)` | async | Refused (`invalid_argument`) while the row is committed by the registration ledger (§2.2): it holds a lock not yet consumed, a funding step of its own may still deliver a lock, or its funding call runs; and for a row this build cannot read. A `Done` row, or one whose identity exists with nothing of its funding outstanding, may be discarded although its `funds_committed` reads `true`; so may a `Cancelled` one (`registration.funded_elsewhere`, `registration.funding_cancelled`). An invitation's claim row (item 64) is refused too, unless `Done` without a failure: once its identity is recorded (its name is not registered yet), and once its identity step has released a signature (the step reads `Marked` or `Sent`), unless a refusal proved the claim did not land (`invitation.already_has_identity` or `invitation.claimed`, failed for good); and one failed for good with `invitation.already_has_identity` while the wallet holds no identity (item 64, D24). | `RegistrationError` |
| `finish_asset_locks(grant)` | async | Tools ▸ Repair "Finish transfers": resumes tracked asset locks that no flow finished. Not gated by the journal: it resumes committed locks and builds none. A registration lock no identity can be made from gets no row, counts as `still_pending` and, once it has its proof, holds up no registration: one below Platform's floor for this app's keys, or whose credit is not its transaction's first output. It also applies the wallet's proved top-up locks (DP1-06, §2.8 `resume_top_up`), which needs a grant with `max_duffs` ≥ 1 (none spent); without one they count as `still_pending`. `FinishReport` sums registrations, top-ups and, last, the unfinished transfers (§2.14): each eligible `ready` lock (for Shielded, only this device's known self-deposits) is finished once, one at a time and in txid order, under this call's lease (`checking`, `confirming`, `notActive`, `unsupported` and `tooSmall` ones count `still_pending`, not tried: a `checking` lock's apply may already have executed, and `finish_transfer` "Check again" tries it; one found finished when read again, by another finish meanwhile, counts in no field); `by_kind` holds a `TransfersReport{kind, resumed, completed, still_pending}` for each kind that had any, and `unread` names each kind whose transfers could not be read (the dispatch journal unread, its side not open), none of whose locks is counted. `already_used` counts the type-4 locks, and the restored type-5 ones, Platform answered "already consumed" for their exact outpoint (unproved): taken as finished elsewhere, no longer listed, not settled (§7 item 79, §2.14). The whole call is admitted as a signing call (as `resume_shield` is), registrations and top-ups included: an in-app close is refused while any of it runs (a change from 0.1, where its registrations and top-ups did not hold a close back). Its shields run last, one apply at a time, so the Join page's "Finish transfers" returns after them: each can take an Orchard proof, Platform's broadcast-and-wait and, when Platform refuses the lock's InstantSend proof, up to 300 s for a ChainLock proof; Join shows only its busy button meanwhile, no per-lock progress. Platform's unproved "already consumed" for a pending top-up lock counts it `resumed` and `still_pending` (it stays pending); for a settled one (historical or resolved, §7 item 44) it counts in none of the fields. | `RegistrationError` |
| `prepare_faucet_lock(grant)` | async | Developer builds only. Derives a fresh registration asset-lock key (`m/9'/c'/5'/1'/…`) and returns its id and compressed public key for the faucet's `POST /api/asset-lock-proof` (§5). Outside developer builds: `platform.feature_off{feature: "faucet"}`. | `RegistrationError` |

**Done (DP1-02, Contract-Version 14, item 40; its review rounds added `registration.coins_locked` (Sol r1, DEC-171),
`RegistrationStatus.name_failure` and `profile_failure` (Opus-high), `RegistrationError::InProgress { draft }` and
`RegistrationWait::FundingUnknown` (the ownership model), the row failures `registration.funded_elsewhere` and
`registration.funding_cancelled` (its rev2), `start_registration_past_unknown_funding`, `registration.not_synced` and
`registration.funding_unknown_recent` (DEC-197), and `RegistrationWait::NeedsFinish` (DEC-198 am.1)).** What the
bodies decided where the rows leave room:

- **Costs.** The lock is 0.03 DASH (3 000 000 duffs) for a plain name, as the iOS wallet locks, and for a contested
  one the contest fund at the network's protocol version plus 0.05 DASH: 0.25 DASH (iOS's figure) before protocol
  version 14, 0.15 DASH from it (§7 item 68); either is raised when the credits below need more. The fee is the funding permit's own bound,
  `fees::asset_lock_coins`, over the n coins the lock takes, the fewest that pay it (81 + n × 149 bytes at
  100 duffs/byte, plus a rest of up to 18 200 duffs the builder gives to the fee instead of returning it). A build
  that costs more, because the coins changed since, is refused before it is signed (D29 of DP1-09). `grant.max_duffs` is the
  total plus one duff for a Core-funded lock: the funding call charges the total, and the identity step's proof
  signer needs a Funding budget left (the one duff Finish transfers asks for); it is never charged (D30 of DP1-09).
  `grant.max_credits` is IdentityCreate (bounded at 300 000 000 credits until DP1-06's cost table) plus
  `register_name`'s grant for the label and the temporary label, plus 300 000 000 with an `initial_profile`.
  `start_registration` checks the grant's Funding cap (without redeeming it) and the balance against lock + fee
  before it writes a row (`platform.grant_exceeded`, `registration.funding_insufficient`), and the funding step
  checks the lease again. Registration, identity top-ups and typed moves to Platform or Shielded use the free
  balance. A held coin of a collateral's size without its own lock refuses the funding. The collateral sizes are
  1,000 and 4,000 DASH. At those sizes a masternode operation, a shared session or a pending history entry
  also refuses funding, even with a lock row. Excluded coins stay excluded. Tracked asset-lock inputs of those
  sizes without their own lock row stay available. All other held coins, including coins locked only by the
  library, are left out of the funding. A short free balance reports
  `funding_insufficient{needed, available, held, held_reason}` with optional `held` and `held_reason`. The funding step checks under the wallet's
  coin fence (E0-04 §2a.6) and
  holds it through the library's coin selection and signing, until the library tracks the lock it built (DEC-173 (3)):
  "Lock unspent", the dust protection's locks and every engine build wait for it, so a lock lands before the check
  or after the build, never between. From then on the built lock's inputs read reserved in every coin view,
  derived from the library's tracked `Built` and `Broadcast` locks rather than stored, so no engine build spends them;
  they are free again once spent or untracked (positively not sent, rejected later, swept), with no reservation of the
  engine's to clean up. Reservations are owner-keyed (DEC-179): a coin is reserved while any payment or CoinJoin
  session claims it, and a lock's untracking releases none of those claims. The funding call permit
  (`funding_call_permit`) takes the fence into the call.
- **Signers.** Identity creation from the tracked lock signs with the lock's one-time key, the `PlatformFunding`
  signer: a grant that resumes a flow before `IdentityRegistered` needs `max_duffs > 0` (the quote's grant does). It
  spends nothing.
- **The registration ledger (DP1-02 ownership model, rev2).** Every decision about which registration lock is
  whose, and every gate, reads one ledger of the wallet, built in one job of its registration actor: the rows, the
  library's tracked locks and identities, the drafts whose funding call runs, and P2b's funding steps (each
  `registration/<n>/funding` step with its key, status, the active attempt's signed txids, the resolved attempts'
  tombstones and whether its marker was written under the durable-record gate, in one read of the lease table). A
  journal that cannot be read fails the decision closed (`storage`, nothing written). A step's claim is `None` (never
  marked, resolved `NotSent`, or resolved with tombstones under a durable record), `Exact` (its calls signed these
  txids) or `Unknown` (marked and possibly sent, with no txid known); `Unknown` is never read as "no funding". A
  recorded outpoint whose txid is a tombstone is voided: a row's live outpoint is its recorded one unless voided. A
  lock is consumed when it is tracked `Consumed`, its identity is discovered, or a row holds it with an identity. A
  step's signer is its draft's row, or, once that row is gone, its heir: the oldest readable Core-balance row at the
  step's index with no live outpoint, no identity and no step of its own whose funding key (registration, index,
  account 0) is exactly the marker's. The step's holder is the row whose live outpoint is a lock the step signed; its
  row is the holder, else the signer. A step is outstanding until its claim is `None` or every lock it signed is
  consumed and held, or consumed with no open row of the step left to receive the identity; with no row it is an
  orphan. A row is `Funded` (it holds a live lock not consumed), `Awaiting` (an outstanding step, and it is open: no
  live lock, no identity), `Closed` (an outstanding step it is no longer open for), `Settled` (its identity exists, or
  its live lock is consumed, nothing outstanding), `Cancelled` (open, no outstanding step, its funding call not
  running, and another row holds its step's lock (`registration.funded_elsewhere`), or it records a voided outpoint
  or its step's claim is `None` while the marker stands (`registration.funding_cancelled`), or it already failed with
  that code) or `Unfunded`; a row this build cannot read is committed when it records an outpoint or identity, has a
  step, or a lock no row holds may be its. A lock no row holds live and not consumed is `Dead` when it is a tombstone
  or a non-outstanding step signed it, `Step` while an outstanding step signed it, `Parked` while a row this build
  cannot read may own it (DEC-173 (2)), `Contested` while an `Unknown` step with no lock of its own may have built it
  (its index, or a lost one, unless its amount differs from the step's row's), else `Free`. A `Step` lock may go only
  to its step's row while that row is open, its funding call running or not, else (that row gone, or readable and not
  open) to a recovery row; a `Free` lock to an open `Unfunded` row whose funding call does not run, or a recovery row;
  a `Contested` lock only to a recovery row, and only while every step contesting it is wedged ("The wedge" below);
  no other lock to anyone. A row is committed while `Funded`, `Awaiting` or `Closed`, or while its funding call runs;
  the gates read that. `RegistrationStatus.funds_committed` keeps E0-04 §16.5's meaning: committed, or a Core-balance
  row that holds or held a lock (an outpoint, an identity, a phase past funding), so a `Settled` or `Done` row still
  reads `true`; a `Cancelled` row reads `false`. Terminal evidence is written by the run for its own row at the top of
  `KeysPrepared`, `FundingSent` and `ProofWaiting`, and by "Finish transfers" for every row, never while the row's
  funding call runs: a consumed lock the row's step signed, held by no row, goes to the open row with the identity
  discovery reports for it (outpoint, identity, the identity's index, phase `IdentityRegistered`, the failure
  cleared; no funding and no identity creation follow), and until discovery reports it the row waits at `Network`; a
  voided outpoint is cleared (back to `KeysPrepared`), the exact tombstone only; a `Cancelled` row is failed with its
  code, not retryable, and its automatic backup is taken again. The rest of this section names what each path does
  with the ledger.
- **In progress.** `registration.in_progress { draft }` names what blocks a new registration: a row with no failure
  that is not `Done`, a retryable failed row, or a committed row that is not `Done`, never a `Cancelled` one (a row
  this build cannot read while committed); else an orphan funding step (`draft` is then `registration/<n>/funding`).
  **The wedge (DEC-197).** A funding step whose call released a signature and recorded no lock reads `MaybeSent` for
  good, and Repair refuses it. Its row stays committed (`waiting: FundingUnknown`) and can't be discarded. Nothing
  attaches the step's lock to it (DEC-198). The only exit is `start_registration_past_unknown_funding`, which starts a
  new draft past the step once SPV is synced and an hour has passed since the release. The new draft has its own index
  and lock. If the earlier lock confirms, it goes to neither row: "Finish transfers" recovers it (DEC-198 am.1) in a row
  with an index of its own, at which the library then tracks the lock (it takes no lock tracked at another), and a
  new draft whose index it leaves unattributed meanwhile waits `NeedsFinish`. Before that call, the
  UI shows this copy and the user confirms it: "An earlier registration's payment could not be confirmed, and it may
  still appear on the network. You can start a new registration now. The earlier payment may still confirm. If it does,
  its funds show up as a transfer this wallet can recover later with Tools ▸ Repair ▸ Finish transfers, as a separate
  identity, so you may have paid for two registrations. The earlier registration can't be discarded." On
  `registration.funding_unknown_recent`: "The earlier registration's payment may still go through. Try again in
  {wait}." It names no age: after a device clock that was ahead at the release is corrected, only the wait is known. With `wait_secs` none, the step shows no release time (P2b's `funding_release.at`;
  the call fails closed): "This wallet can't yet tell when the earlier registration's payment was sent. Try again later." On
  `registration.not_synced`: "Wait until the wallet has finished syncing, then try again."
  A `Cancelled` row is discarded, never resumed: to register again the user starts a new registration. A row this build cannot run reads as failed, not retryable: a
  `funding`, `initial_profile`, `phase` or lock outpoint it does not know is `registration.unsupported`, and
  `FaucetAssetLock` is `platform.feature_off`. An `Invitation` row runs (DP5-02, item 63). The failure is derived when read, never written: an unknown row is never funded, advanced
  or deleted (`discard_registration` refuses it), and stays as written for the build that can read it. Every
  encoding of the row, the profile included, is read before anything is funded.
- **`label`** is stored as typed; a `temporary_label` is kept only for a contested label and must itself be
  uncontested (`invalid_argument`). An `initial_profile` naming an avatar candidate is `invalid_argument` until
  DP4-02's `prepare_avatar`.
- **Funding failures (H12).** The funding call runs under P2b's funding call permit (E0-04 §2a.5, §2a.6): the
  step's marker is durable before the library starts, and the library signs with the permit's funding signer, which
  records the sighash of every signature. When the library stores the lock it built (`Built`, through the changeset
  tap, which writes the outpoint to the row: §3.4 Restore rule 3), before the broadcaster sees it, the engine checks
  each input against those sighashes and journals the lock's txid and inputs as the funding step's `signed_lock`
  before the persister takes it. Before the call an `Awaiting` row records its own step's lock if it is tracked, and
  otherwise fails `platform.broadcast_unknown`, not retryable, funding nothing; a `Closed` row fails the same way; a
  `Cancelled` row stops; an `Unfunded` row checks its index (below), then funds. After the call a fresh ledger
  decides, never the call's result alone: the row's live outpoint, when the step signed it (the tap or "Finish
  transfers" wrote it), or else its own step's tracked lock is recorded (`ProofWaiting` after an InstantSend
  timeout); an `Ok` naming a lock the step did not sign is logged and never recorded. Without one, a step whose
  claim is `Exact` or `Unknown` fails the row `platform.broadcast_unknown`; only a `None` claim reads the call's
  error: a `NotSent` (P2b's `NotSent` row superseded the marker; nothing was signed) sends the row back to
  `KeysPrepared`, retryable, with the library's code, a refusal before the call fails with the refusal's code, and
  anything else fails `platform.broadcast_unknown`. Such a row counts as in progress and refuses discard while it is
  `Awaiting`; the tap or "Finish transfers" gives it its step's lock when it is back (the row resumes at
  `FundingSent`, no second row). The row's record of its lock, and the tap's, are retried; one that still fails ends
  the run with `storage`, the row unfailed at `KeysPrepared` and its index, `Awaiting` its signed lock.
- **Settled after the identity.** Once the identity exists the flow cannot fail for good: its funds are spent. A name
  step settles only on a refusal positively identified as one a retry would meet again, from an explicit list:
  `name.taken`, `name.contest_open`, `name.locked`, `name.invalid`, `name.unavailable_for_invite`, and for either
  step `platform.grant_exceeded`, `platform.insufficient_credits`, `platform.invalid_argument`,
  `platform.seed_mismatch`, `platform.feature_off`, `platform.not_implemented` and `identity.keys_missing`. The name
  step records the code in `name_failure` and the flow goes on to the profile; the profile step records it in
  `profile_failure`; either way the row ends `Done`, and counts as in progress no longer. Claiming a name for the
  identity is the names flow's (`register_name`), publishing the profile `update_profile`'s. Anything else waits at
  `Network`: an outcome that may yet land (`broadcast_unknown`, `will_be_sent`), a proof or trust failure, the network,
  `internal` (the SDK's `ExecutionNotProved` and `IdentityNonceNotFound` map there) and any error the library
  flattened (platform-wallet's DPNS registration error, with DP1-03's reconciliation lookup inconclusive). Both steps
  read Platform before they write, so the retry finds what landed. A closed session stops the run and a `storage`
  error ends it, the row as it was; parks stay the step's own. A row an earlier build failed for good after its identity is
  settled too: it counts as in progress no longer and may be discarded (a row this build cannot read never is). The
  profile step reads Platform's profile first, as Platform keeps one profile document per identity: one that says
  what the row's does (the fields the row leaves out are not compared) counts as published, a different one is
  revised under `update_profile`'s rules (the fields the row sets replace), and without one the profile is created.
  A refused put is checked against Platform once more, so a put that landed meanwhile counts as published; a recheck
  that fails decides nothing and follows the read's rules (a trust or proof failure and the network wait at
  `Network`, `storage` ends the run, a closed session stops it), never settling the row. A step killed after the put
  therefore resumes to the same profile.
- **Indexes.** A flow takes its identity index after the sync hold, one past every index the wallet's identities,
  tracked registration locks and rows use, chosen from the rows read in the write's own job of the wallet's
  registration actor, so no two flows take one index. The hold (Restore rule 1)
  lasts until SPV has synced and the bring-up's discovery has answered which indexes the seed uses (`Ready`,
  `NoIdentity`, `PartialAccountsPending`, `SeedBindingUnverified`). Until SPV has synced the flow waits at `Sync`; a
  bring-up that runs again only at the first unlock (`IdentityUnsettled`) parks it at `Unlock`; while the bring-up
  runs, or ended without that answer (`NotRun`, `PartialNoIdentity`, `DiscoveryFailed`, `IdentityScanIncomplete`),
  the run waits at `Startup` with its lease and has the bring-up run again (§7 item 46). The
  funding also waits at `Sync`, with nothing signed and no failure, while P2b's gate holds another tracked
  `Built`/`Broadcast` lock the catch-up has not resent (`will_be_sent` naming that lock, not the step). The
  index is a field of the row, never derived from the library: a lock the library rebuilt from the chain says index
  0 whatever index funded it, so a lock's index is known only while it is live (`Built`) or when it is not 0. A flow
  owns what is at its index only by its own lock: a lock whose known index is the row's and that no row holds or
  signed, and the identity derived from that lock's outpoint. An identity at the index derived from a lock another
  row holds or signed, or one another row holds, sends a flow that is not yet funded to a new index; so does another
  row at the index that holds a lock or identity, is committed, or is older. Anything the flow cannot attribute (an
  identity at the index whose lock is `Contested` or `Parked`, or that no lock proves, a `Free`, `Contested` or
  `Parked` lock whose index is unknown, another draft's outstanding step at the index) stops the flow before
  funding, waiting at `ChainLock`; another draft's step at the index that is no longer outstanding (settled or
  cancelled) sends it to a new index. New indexes skip the key index of every step in the ledger, standing, settled
  or cancelled, so no row funds at another draft's step index. An identity with no lock to prove it is never adopted; the row waits until it is discarded
  (`register_name` then names the identity).
- **Waits.** A running flow waits for the sync, for the network (backing off to 60 s), for its proof and for a lock
  the library untracked to be tracked again, in its own task, keeping its lease, so one grant carries it through.
  The `ChainLock` wait has no limit, in bounded waits (the library's own unbounded wait gives up after 180 s). An own
  key is dropped when the InstantSend window ends; a key given later lasts its own hold. A flow parks, ending its run
  and lease, only at a step that needs an authority it lacks, or at a bring-up hold above. A row no task drives
  reports the wait derived from the row and the world, never a wait left by a run that ended.
- **`resume_registration`** with a grant uses it whatever `waiting` says, so the flow does not stop at its next
  signing step; without one the flow runs its keyless steps (the sync hold, the proof wait) and parks at the first
  that signs. A flow that runs already takes the grant: its parked lease through `rebind_lease`, or, when it has no
  lease that signs, a new lease handed to its run. A row failed for good is `invalid_argument`.
- **One owner per row (DEC-171), one actor per wallet (DEC-173).** A run, `discard_registration`,
  `resume_registration` and "Finish transfers" act on a row only under its claim: they raise the row's persisted
  `owner` generation, and every write and delete names the generation it holds. Every claim, every read of a row
  that leads to a write and every write runs as a job of the wallet's registration actor, one at a time in the order
  sent, and runs to its end whatever happens to the task that sent it: no claim or write of an aborted task lands
  after a newer one, and an unloaded wallet's flows are forgotten in a job, so a claim sent before the unload is
  forgotten with them. A run whose generation was taken stops at its next write or at its funding call. Evidence the library reports (the
  changeset tap's outpoint, and "Finish transfers" giving a stranded lock to a waiting row or to a new row) is read
  and written in one job, under the owner read with it. The tap's lock goes, among the rows at its known index with
  no lock that the ledger lets take it, to the row whose funding call runs, else to the oldest. `resume_registration` asks the running
  flow to take its grant rather than start another run.
- **`discard_registration`** takes the flow's claim between library calls: a call running refuses it, and so do a
  row the ledger reads committed and a row this build cannot read, and then the flow runs on from its row as it is (a run it stopped
  starts again). It never waits for a run. A funding call's outcome is written before the call counts as ended. The
  row is deleted only under the claim and while its phase and outpoint are the ones the decision read.
- **`finish_asset_locks`** first writes the ledger's terminal evidence for every row (above), then, on a fresh
  ledger, gives every tracked registration lock of account 0 that no row holds and that is not consumed a row, as the
  ledger lets it: a `Step` lock to its step's row while that row is open, its funding call running or not, else to a
  recovery row when that row is gone or readable and not open; a `Free` lock to the row at its known index, else
  (index unknown) to the oldest `Unfunded` row waiting for a lock (no failure, or a retryable one) whose amount it
  covers, else to a recovery row. A recovery row is a new row with label `""` at a fresh index, which skips the name
  step; it is only ever made for unspent value (a consumed lock settles its step instead). A `Contested` lock
  goes to a recovery row only when every step contesting it is wedged; a `Parked` or `Dead` lock goes nowhere. `still_pending` starts from the ledger read after these writes: the outstanding steps no
  row holds a lock of, plus the `Parked`, `Contested` and `Free` locks (an `Unknown` step and a lock it contests
  count as two). While the funding hold lasts (the indexes the seed uses are not known yet) it writes nothing and
  reports the same count. It
  then runs each row funded by evidence (an outpoint, or a funded phase), except an invitation's (item 63), once under
  the grant, without waiting for a proof; a `Built` lock is resumed briefly so the library broadcasts it again. A row without its proof parks alone:
  the grant's lease keeps its key for the other rows. `resumed` counts the rows it ran. A row whose run fails (a
  `storage` error) is logged and counted in `resumed` and `still_pending`; the other rows run on.
- **`prepare_faucet_lock`**, and `FaucetAssetLock` funding: no build is a developer build yet, so
  `platform.feature_off{feature: "faucet"}`.
- **`waiting`** is derived, never stored: the running flow's own wait, else, for a row no task drives, for an
  `Awaiting` row (failed or not) `FundingUnknown` when a step of its is `Unknown`, `Network` while discovery has not
  reported the identity its step's consumed lock created, and `ChainLock` otherwise, `Sync` or `Startup`
  before funding while the hold lasts, `ChainLock` for a lock without a proof or evidence it cannot attribute
  (`NeedsFinish` when only locks "Finish transfers" recovers past wedged steps leave its index unattributed),
  otherwise `Unlock` or `Authorize` by the vault's state. An orphan step's entry waits the same way and is read-only:
  `resume_registration` and `discard_registration` refuse its draft. `failure.needed`/`available` and the optional `held`/`held_reason` of `registration.funding_insufficient` are computed when read.
- **`contest_ends_at`** is the end (UNIX s) on the identity's contest watch row for the label (DP1-04, item 45): set
  when `register_name` learned it or the watch read it from the end-date index; `None` while unknown and once the
  contest resolved (the row is gone).
- **On E0-04.P2b (Mode B):** the funding step runs under P2b's funding call permit, which charges the Funding budget
  (the cap is also checked before the call), writes the funding marker, counts released signatures and records the
  signed lock (above). The identity step runs under P2b's step permit (`registration/<draft>/identity`, resumable):
  a call that released a signature and failed reads `MaybeSent`, and one whose signer met the lock parks the flow.
  Still waiting on P2b: `DispatchResolved` for a flow's steps, and
  the catch-up pass that resumes parked flows at session open and unlock. Until then a parked flow moves on
  `resume_registration` or "Finish transfers". The Funding cap holds per lock: a host lease passed by id that funds a
  second registration is charged by P2b's permits, not here. `register_name` accepts a vault grant or a lease id
  (§1); the flow's name step runs under its own lease through `register_name_for_flow`.

### 2.3 Names

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `check_username(label)` | free, pure | The rule checklist (F4: 3–23 characters, `[A-Za-z0-9-]`, no edge hyphen, no `--`), the normalized label and whether it is contested. A bad label is `valid: false`, not an error. | `NameError` |
| `name_availability(label)` | async | `Invalid{rules}`, `Available{contested}`, `Taken{owner}`, `ContestOpen{ends_at, contenders, joinable}`, `Locked` or `Unknown`. `joinable` says whether `start_registration` would still take the name (§2.2), or one of the wallet's identities is already in the contest; it is `None` while the vote's end could not be read, and `false` for a vote past its end and not settled yet, or one Platform left open for good (protocol version 15: its winner's document cannot be read or written; it is listed under an end no block reaches). Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. | `NameError` |
| `register_name(identity, label, grant)` | async | An extra name, or the name of a registration that parked before it. Its cost is budgeted, not capped: an estimated fee bound plus, for a contested label, the contest fund to join, which the grant's `max_credits` and the identity's balance must cover before the grant is redeemed or anything is sent (`platform.grant_exceeded`, `platform.insufficient_credits`; a refused grant stays usable). The fee bound is an estimate until DP1-06's cost table and E0-04's per-transition accounting; Platform may charge more. A contested label returns `ContestStarted{ends_at}`; joining another identity's contest past its join deadline, by the later of this machine's clock and the network's time, is `name.contest_open`, and one whose join deadline is unknown `platform.unavailable`, with nothing spent and nothing left pending. (A registration's own name step goes by the network's time alone: its identity is paid for. A label whose write may be in flight is given up only by the network's time in either.) A plain name registered while the identity's own contest is open becomes its temporary name. `grant` may be a lease id (§1); a vault grant id is redeemed into a one-shot lease that ends with the call. Either way the write runs under a call permit of the lease, charged the cost in credits, so a vault lock waits for it (E0-04 §2a.3, P2b). What became of a write comes from Platform only: a label whose write may be in flight is no owned name, and a retry (or the identity's next registration) asks Platform and records the answer. | `NameError` |
| `set_main_name(identity, label)` | async | Picks which owned name the identity shows; `None` clears the pick. A name the identity does not own by Platform's evidence (a label whose write may be in flight included) is `invalid_argument`. The pick is the user's and sync never rewrites it (#4978). A stored pick, like every name-pref write (pending, refused, temporary, contested), is signalled `Platform{Identities}` (DP6-01). | `NameError` |
| `main_name(identity)` | async | The name the identity shows: the pick while owned, else the label it last contended for once won, else the contested label it owned when it contended for another (#1771), else the temporary name during an open contest, else the name it got first by Platform's acquisition time (the marketplace row's `$transferredAt`, else `$createdAt`, else the library's stamp; untimed names last). `None` if it owns none. | `NameError` |
| `contest_status(identity, label)` | async | The own contest as Platform's vote state shows it now (one vote-state query): `state` `Open` (voting, or ended and waiting for the block that resolves it), `Won`, `Lost{winner}` (`winner` `None`: resolved with no winner) or `Locked`; `ends_at` (UNIX s) from the watch row, else from the end-date index while open; the contenders of the first page in Platform's order with their votes and `is_self`; the lock and abstain votes; the temporary name preference when a current DPNS lookup confirms that the identity owns it. An outcome found for a watched contest is applied as the contest watch applies it (item 45): journaled, the label out of the open contests, the row gone. A label the identity neither contends for (on a page that lists every contender) nor watches is `invalid_argument`; one it watches that DAPI does not show yet is `Open`. **Implemented (DP1-04).** | `NameError` (`identity.not_found` for an identity the wallet lacks; `invalid_argument` as above or for an id that is not Base58; `name.invalid` for a bad label) |
| `search_users(prefix, limit)` | async | DPNS prefix search. Only the prefix goes to DAPI: trimmed and normalized (homograph-safe, lower case); blank or `limit` 0 is `invalid_argument`, a prefix no label could start with (anything outside `[a-z0-9-]` after normalizing, a `.dash` suffix included) returns no hits without a query, and `limit` is capped at 100. Hits in Platform's order, each with the label as Platform spells it and the identity's profile (the hits' profiles in one query, `$ownerId In`, once per identity; a failed fetch shows no profile). `relation` is relative to the wallet's main identity (`IsSelf` for it; `Stranger` with no main identity or no contacts snapshot yet). `unverified` (§5): the label as that identity's unless the names' fetch verified, and the profile shown unless the profiles' fetch did. Search writes no trust records. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. **Implemented (DP2-03).** | `NameError` |
| `resolve_user(username)` | async | Exact lookup: trimmed, one `.dash` suffix dropped (any case), normalized; `None` if no such name, and without a query for a label DPNS cannot hold. Hit as in `search_users`. An answer that names another owner, or none, takes the name from any contact who still showed it, the saved copy included, once no contact payment is in its gate (DP3-04 D41); the contacts are then signalled `Platform{Contacts}`. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. **Implemented (DP2-03).** | `NameError` |

### 2.4 Contacts

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `contacts(identity, q)` | sync | The sections asked for (empty = all; each once, in the query's order), sorted, filtered by `text`. From the library's memory: the identity's sent and incoming requests, established contacts, ignored senders, cached contact profiles and deferred contact-crypto queue, and the Core wallet's DashPay accounts. One relation per contact, by precedence: `Contact`, then `Ignored`, then `PendingIncoming`, then `PendingOutgoing` (ignoring a contact's identity leaves the contact). Sections: `Requests` (incoming), `Contacts`, `Pending` (outgoing), `Hidden` (contacts with `hidden` set, and ignored senders, which un-ignore from there). `channel`: `NotEstablished` unless a contact; `Broken` as the library flags it; `SetupPending` while an account op (`RegisterReceiving`, `RegisterExternal`) is queued, or while the account that pays the contact is missing or was not built from the contact's current request, which the library builds or rebuilds with the signer; else `Ready`. `since` is the request a row rests on (for a contact the later of the two), `last_activity_at` the latest of that and its DashPay payments' block times (unconfirmed and failed payments do not count), all UNIX seconds from authoritative times only (DEC-114), so a restore that replays the same contacts sorts them the same way; ignored senders have neither. Declared residual: the library replaces a contact's request in place when either side rotates its key, so `since` and that request's time then show the rotation. Requests and Pending are newest first whatever `sort`; Contacts and Hidden follow it: `DisplayName` by the shown name (the first non-blank of alias, display name and username, else the id; case-folded), `Username` with known usernames first, `DateAdded` and `LastActivity` newest first with unknown times last; ties by id. `text` (trimmed; blank filters nothing) matches the username, display name or alias case-insensitively (an `@` in front is dropped), or, from four characters, the start of the id. `display_name` is the cached contact profile's as it is shown (`dw_uri::text::profile_name`: no characters that cannot be seen or that change the text's direction, and no `@` at the start of a word). `username` is the contact's DPNS name, of its names (the first ten domains Platform returns for the contact, those whose owner and `records.identity` are the contact, ordered by normalized label): the one the wallet added it by (`send_request`'s `username`) if the contact holds it, unless the contact also holds a contested name, which then shows; otherwise the first. The wallet's chosen names load from app.sqlite in the background on the first read of a session that fetches names, and signal `Platform{Contacts}` when they land. The names are fetched in the background, one contact at a time with a 30 s limit each, and kept in memory for an hour (a failure retries after a minute) and in app.sqlite (the wallet's local scope, not in a `.dwbackup`), so a new session shows them until its first fetch answers: a read never waits for it, and a name that lands or changes signals `Platform{Contacts}` for the identities that showed it. `unverified` (§5): the contact's `profile` if one is shown, its `dpns_label` if a username is shown (the record of that spelling as the contact's), and each `contact_request` the relation rests on (none for an ignored sender), each by the content shown (DEC-183). A contact's identity has no record of its own: its verified requests bind the keys and the xpub the channel uses. The library keeps no contact usernames, so the engine reports every name of the contact as a fetch lands them to E0-10b's re-fetch, which verifies the names shown; a fetch that finds the name gone withdraws it, and one no longer shown for another reason (a forgotten wallet, a dropped relation) stays listed for the session, where at worst it is re-fetched while unverified. While any writer holds the wallet's state (a sync pass, SPV processing a block) the last snapshot answers with `updating: true` (none yet: empty sections, and an identity it lacks is no error); once the writer is done the engine rebuilds the snapshot and signals `Platform{Contacts}` for each of the wallet's identities (`Identities` when it has none). Reads write nothing and make no news: catch-up silence is the tap's (DEC-125/135/139). Re-query on `Platform{Contacts}`, `Identities` and `Payments`, and on the wallet's `HistoryChanged`: a block that mines an already-confirmed (InstantSend) payment moves `last_activity_at` with no Platform change. **Implemented (DP2-01).** | `ContactError` (`identity.not_found` on a live read of an identity the wallet lacks; `invalid_argument` for an id that is not Base58) |
| `contact(identity, contact)` | sync | One contact in any relation, as in `contacts`, with its profile, private details and both request times; `None` if unknown. While a writer holds the state and the snapshot lacks the identity, `platform.unavailable` (not "unknown"): re-query on the `Platform{Contacts}` that follows. `publish_state` is `DeferredUntilTwoContacts` for a contact while the identity has fewer than two, else `Published` when the details shown are what Platform holds for the contact (the digest DP2-04 records, held in memory and loaded in the background on a wallet's first read, item 42), else `Local`. `payment_lock` is the pair's lock, as `payment_lock` reads it (DP3-01). `usernames` is every name of the contact the last fetch found, as `contacts` orders them; `summary.username` is the one shown. **Implemented (DP2-01).** | `ContactError` (as `contacts`; `platform.unavailable` as above) |
| `pending_setup_count()` | sync | Over every identity of the wallet: contacts whose channel is `SetupPending`, and requests with a queued auto-accept ("Unlock to finish setting up N contacts"). From the last snapshot while a writer holds the state; `platform.unavailable` with none yet. Re-query on `Platform{Contacts}` for any of the wallet's identities and on `Identities`. **Implemented (DP2-01).** | `ContactError` |
| `eligibility(identity, contact)` | async | Before any prompt: `Ok`, `NoDashPayKeys`, `IsSelf`, `AlreadyContact`, `PendingOutgoing`, `PrivateRequest`, `PendingIncoming`, `ContactCannotReceive`. The wallet's own state answers first, in that order after `IsSelf`: a contact, our request out, theirs in (an ignored sender's is gone, so it is neither; one that came privately, through DashPay's private store, is `PrivateRequest`, #1298), then our identity's own DashPay keys (an enabled ECDSA `ENCRYPTION` and `DECRYPTION` key; their contract bounds are not checked, as on iOS); none of these asks Platform. Only then is the contact fetched: unknown to Platform is `identity.not_found`, one with no enabled ECDSA `ENCRYPTION` or `DECRYPTION` key (the SDK's recipient key) `ContactCannotReceive`, else `Ok`. A fetch that fails is its `platform.*` error, never `Ok`. Writes nothing and needs no grant. **Implemented (DP2-02).** | `ContactError` (`identity.not_found` for an identity the wallet lacks, or a contact Platform does not know; `invalid_argument` for an id that is not Base58) |
| `send_request(identity, to, scan, username, grant)` | async | Sends a contact request. `username` is the name the user added `to` by (a search hit's, or a link's), `.dash` optional; one DPNS could not hold is `invalid_argument` before anything else. It is chosen in memory before the send, so no read the request signals shows `to` by another name, taken back if the send fails, and kept in app.sqlite once the request is out (the wallet's `dp_contact_name/<contact>` setting, so it goes with the wallet's settings into a `.dwbackup`); `to` shows by it wherever it shows (see `contacts`'s `username`). `scan` is the id in `ScannedContact.code` (`AutoAcceptClaim{scan}`) when the request comes from a `dapk` QR: the engine then sends it with the auto-accept proof (`send_contact_request_with_external_signer` with `AutoAcceptProofSource::SignWithKey`, the key and expiry of the scan, so that the send does not re-resolve the username the scan verified; DP2-02). The send claims the scan first, atomically: while one send holds it another is `contact.request_pending`, and a claim makes one proof (taking the proof source consumes it), so one scan never makes two requests. A send refused before it signs (a locked vault, an ineligible target, a refused grant) releases the scan for a retry; once it has signed the proof, the request may have been broadcast, so the scan is spent whatever happens next (fail closed). A scan within 60 s of its expiry when the send would redeem its grant is `contact.scan_expired`, the grant left unused (the key goes out with a request Platform receives a little later). Scans go with their wallet (removal, unload) and with the session's close, a claimed one included; the 16-scan bound never evicts a claimed one. An unknown, spent or expired scan is `contact.scan_expired`; a scan for another identity than `to` is `invalid_argument`. The outcome is `Pending` like any send's: the code's key is only claimed to be the recipient's (`verify_scanned`), so the auto-accept is unconfirmed until the recipient accepts. A scan whose shown name or profile was unverified (§5) says so to the send, which confirms before it auto-accepts on Platform's word alone. An ineligible target is `contact.ineligible{reason}` with the `eligibility` answer. With an unverified scan, while Platform writes wait for masternode sync (§4, `TrustProvider::writes_wait`, the `Enforcing` mode only), the send is `platform.context_unavailable`: once SPV's quorums have synced, the library's proof-checked fetch of the recipient confirms what was shown (Q8). Then, before the grant is redeemed: the identity's proved balance below the quote (`CONTACT_REQUEST_CREDITS`) is `platform.insufficient_credits`, a grant capped below it `platform.grant_exceeded`. The document is signed with the identity's first `HIGH` or `CRITICAL` authentication key that the vault holds, never the `MASTER` key (§2.11, item 41); an identity with no such key is `identity.keys_missing`, the grant left unused (its redemption checks that the vault holds the key, item 41). The ECDH runs through the vault's contact crypto. The write runs under a call permit charged the quote from the lease's credits budget (item 39): the quote goes back if the write fails before it signs anything (`Cancelled`), and is kept once a signature is out, whatever the outcome (item 41). A write that fails is read back from Platform: if the request is there it is the outcome, else the write's error. `Pending{request}`, or `Established` when the contact's request was already in. Every write of an identity (this, `accept_request`, `enable_dashpay_keys`, DP1-03's name writes, and DP1-02's name and profile writes) runs alone, under one per-identity lock. **Implemented (DP2-02).** | `ContactError` |
| `accept_request(identity, from, grant)` | async | Sends the reverse request, as `send_request` signs and reads back. Needs the contact's request in the library (`invalid_argument` "no contact request from this identity" otherwise; `contact.already_contact` for a contact; `contact.self`); a request that came publicly (`contact.ineligible{PrivateRequest}` for one that came privately: this app replies only with a public request, which would publish the relationship its sender kept private, #1298); our own DashPay keys (`contact.ineligible{NoDashPayKeys}`); and the quote (`CONTACT_REQUEST_CREDITS`) as `send_request`. When our request is already on Platform the library adopts it and sends nothing. Returns `Established{request}`, `request` our side's. An "Accept and pay" lease (`AcceptAndPay`) runs the accept as one of its calls, so the idle reaper never ends it during the accept and the payment's `prepare` still finds its `Payment` part (E0-04 §16). **Implemented (DP2-02).** | `ContactError` |
| `ignore(identity, contact)` | async | Adds to `ignored_senders` and drops the sender's pending request. Local and persisted; nothing goes to Platform, so no grant. Idempotent. **Implemented (DP2-02).** | `ContactError` (`contact.self`; `identity.not_found` for an identity the wallet lacks) |
| `unignore(identity, contact)` | async | Removes it again, and the next sync pass fetches the sender's requests anew; a sender not ignored is a no-op. Local, no grant. **Implemented (DP2-02).** | `ContactError` (as `ignore`) |
| `set_private_details(identity, contact, d, grant)` | async | Alias, note, hidden for an established contact (`invalid_argument` "not a contact of this identity" otherwise; `contact.self`). The alias and note are trimmed, blank is none; DIP-15's encoding over 2031 bytes is `contact.details_too_long{bytes, max}`. Saved with the contact in the library. With fewer than two contacts the publish waits (DIP-15: one `contactInfo` links to the pair's requests): `DeferredUntilTwoContacts`, nothing sent, the grant left unused; the next edit after the second contact publishes. Without a grant: `Local`, or `Published` when Platform already holds these details; an edit of details Platform holds for the contact is `platform.needs_grant{credits}` and does not save the edit, because the library's DashPay pass would put Platform's back over it (with nothing recorded for the contact, the edit reads Platform first, which may apply Platform's details; item 42). With a grant, details that are both shown and recorded as Platform's are `Published` with nothing sent and the grant unused; otherwise the encrypted `contactInfo` is created or updated, as `send_request` writes: refused before the grant is redeemed for no DashPay keys (`contact.ineligible{NoDashPayKeys}`), a watch-only identity (`invalid_argument`), the proved balance below the quote (`DOCUMENT_10K_CREDITS`), a document key the vault does not hold, or more than 1,000 `contactInfo` documents (`platform.not_implemented{call}`, item 42) or a failed fetch of them; a lease of another flow than `PrivateDetails` is `platform.grant_invalid`; signed with the first `HIGH` or `CRITICAL` authentication key, under the call permit and the identity's write lock. A write that signed nothing puts back the details shown before the edit (with none recorded, the edit stays, `Local`). One that failed after signing is read back: details Platform holds are `Published`; otherwise the edit stays, `Local`, with the write's error, until a later read finds it landed or puts Platform's back (item 42). **Implemented (DP2-04).** | `ContactError` |
| `enable_dashpay_keys(identity, grant)` | async | Adds the DashPay `ENCRYPTION` and `DECRYPTION` keys to an identity that lacks them (F9), derived as registration derives them, with ids after the highest the identity has on Platform or in the library (4–5 for a base identity). A key of either purpose counts whatever its contract bounds (unchecked, as on iOS). Reads the identity from Platform first: nothing missing is `Ok` with nothing sent and the grant left unused. The quote (`KEY_UPDATE_CREDITS`) bounds the fee (item 41): a proved balance below it is `platform.insufficient_credits`, a grant capped below it `platform.grant_exceeded`, an identity with no enabled `MASTER` key that the vault holds `identity.keys_missing`, all before the grant is redeemed. So are a withdrawal, a transfer or a Disconnect of this identity that may still execute (`credits.move_pending{id}`; a withdrawal or a transfer for ten minutes after it was signed, then the update takes its nonce) and a read older than a nonce this wallet knows was used, or reads that do not show the nonce and the identity at one state, or show a revision behind the library's copy (`platform.unavailable`): the update signs at the identity's own next nonce and revision, never at another write's. So is a transition approved in DashPay Sign that can still be sent again, while it holds the nonce the update would take (`credits.move_pending{id}`). An earlier key change of this session whose outcome is not known shares its nonce with the update while Platform would take it, and so does one kept in DashPay Sign for the same revision, so of those at one nonce only one can execute and be charged: no more changes can be charged than the person had approved already. One kept there for a nonce after the next is waited for (`credits.move_pending{id}`), unless the update shares a nonce so. Without a nonce to share, the update takes one that a Disconnect Platform can no longer carry out still holds, before the next one. A read too far behind the earlier change to take its nonce is `platform.unavailable`. The IdentityUpdate is signed by the `MASTER` key and by each added key (Platform's proof of possession), and by no other key. The added keys' public keys come from the call permit's identity signer (`derive_public_keys`), which hands out public keys and counted signatures only: its vault signer never leaves the type. Keys Platform confirmed go from the update itself into the library's copy and its storage, whatever a read after it answers; `storage` if they can't be stored, and asking again then finds them on Platform and sends nothing. A failed write is read back: one whose keys are there is `Ok`. Logs the credits charged, measured as the proved balance before less after, against the quote. **Implemented (DP2-02).** | `ContactError` |
| `my_user_link(identity)` | sync | iOS's user link (dashwallet-ios `DashPayUserLink`): `dashpay://user?id=<Base58 identity>&username=<main name>`, the name as `main_name` gives it, percent-encoded (every character outside RFC 3986's unreserved set; a DPNS label has none, so the bytes are iOS's). An identity with no name is `contact.no_username`; while a sync pass holds the identities, `platform.unavailable` (also for an identity the last snapshot lacks, or before the first), and also while its `names_check` is set (DP1-08 D23). The main name may change once the names pass has Platform's timestamps (DP1-03), and the link with it; any of the identity's names verifies. **Implemented (DP2-03).** | `ContactError` (`identity.not_found` for an identity the wallet lacks; `invalid_argument` for an id that is not Base58) |
| `verify_scanned(text)` | async | A plain user link or a DIP-15 `dash:?du=&dapk=` payload, verified against Platform. A user link is parsed as iOS parses it (scheme, host and names case-insensitive; `id` and `username` once each, nothing else) and verifies as iOS's scanner does: its username must belong to its `id` now, else `contact.scan_unverified` ("couldn't be verified on the Dash network"). A DIP-15 code has `du` and `dapk` once each and nothing else (the merchant form `dash:<address>?du=…` is not a contact code, and an empty parameter such as a trailing `&` is refused); `dapk` is the 38-byte key blob (type 0, expiry, 32-byte key), whose expiry, UNIX seconds and the owner's hardened derivation index, must be below 2^31. An expired code is `contact.scan_expired` before any query; a `du` with no identity is `contact.scan_unverified`. The key stays in the engine as a scan for this wallet (16 at most; expired ones go at the next scan, then the oldest; all go with the wallet and with the session), and the result's `code` is `AutoAcceptClaim{scan, expires_at}`; a user link's is `UserLink`. A scan begun before its wallet was removed or unloaded keeps no key (`wallet_not_found`), even if the wallet is back by the time Platform answers. Neither form is signed: a verified scan shows that its username belongs to its identity now, not who made the QR. A code's key derives on a hardened path of its owner's seed (`m/9'/coin'/16'/expiry'`) that nothing on Platform reveals, so no scanner can tie it to the identity; only the recipient can check the proof, when the request arrives. `AutoAcceptClaim` is that claim, unconfirmed until the recipient accepts. Each form trims its username, then drops one `.dash`, once: a user link as iOS does (case-sensitive), a code in any case; the label is then normalized, and nothing drops a second `.dash`. Anything else is `invalid_argument`, which never quotes the text. `username` is Platform's spelling, `relation` and `unverified` as in `search_users`. **Implemented (DP2-03).** | `ContactError` |

### 2.5 Payments and activity (the `TxDraft` recipient is in `send/`, §6)

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `payment_lock(identity, contact)` | sync | The lock an ambiguous broadcast set (`dp_payment_lock`), if any: a contact payment whose broadcast outcome was unknown (`send.broadcast_unknown`), or a `pending` payout from the Shielded or Platform balance (`dp_contact_payout`, item 90). `source` says which; `txid` equals `reference` and is a Core txid only for `core`. Memory only; the locks load with the wallet's identity choices. While it stands, a new payment to the contact from any source is `contact.payment_locked{txid}` (item 48). **Implemented (DP3-01).** | `ContactError` |
| `resolve_payment_lock(identity, contact)` | async | Reconciles the lock with E0-04 §16.6's evidence (§4.1) for the locked payment's txid. `Sent` (an attempt or a Resend finished `Sent`, or the wallet has seen the transaction) clears the lock. `NotSent` clears it only on **positive evidence**: in this process, `dispatch_status(txid)` is `Some(NotSent)` (the send's tombstone), or another transaction spent one of its inputs in a ChainLocked block, by the wallet's store and headers. Where that one pays an address of the contact's it is `Sent`, whatever the amount: the same payment under another txid, or one made again. Their addresses are every one that the app knows of them, and the one the payment paid, which the lock keeps with the inputs (the row's `inputs`: `v2:` and the number of outpoints, the outpoints, `to <address>`). A payment the library lists as one to them counts as well. The lock stays where the app has no header of that block yet, where the other transaction's record is missing, where another input went out in a payment that may have paid them and may still confirm, where the wallet has no address of the contact's own, where the other transaction pays an address that somebody else has too, where something else needed for the answer is missing, where the history did not load whole while an input is not spent for good, and where the wallet has no record of the payment and the lock's row is not whole. A lock without an address, of an older version, gets it at a start from the wallet's record of the payment; without that record it is settled in the same way, by its inputs. A spend the wallet has not heard of is found by a Rescan. Never "not found on chain or in the wallet": a peer may be withholding it. Anything else is `Unknown`, which reads like `MaybeSent` and `None`: the lock stays. The wallet's sighting means a block or an InstantSend lock, never its mempool view (BL-76); the inputs come from the wallet's record of the payment, else from the lock. A payout's lock is settled by its source's evidence (item 90): a Shielded payout's by its dispatch artifact (item 101), with the same outcome a pass's settlement gives; the Platform source's is `Unknown` until it lands. No lock for the pair is `invalid_argument`. **Implemented (DP3-01).** | `ContactError` |
| `contact_activity(identity, contact, cursor, f)` | async | Payments to and from the contact, newest first, filtered All / Sent / Received; 50 per page, `cursor` the previous page's `next_cursor`. Attributed as history records are (item 47): one item per transaction and direction, `amount` what the contact got or sent (no fee), mined ones by block time with unmined ones first (`timestamp` the history's display time, the earlier of first-seen and block time, so a payment reads the same time here as in the history), abandoned, not-accepted and conflicted ones left out. A contact never paid is an empty page, not an error. Re-query on `Platform{Payments}`, `Platform{Contacts}` and the wallet's `HistoryChanged`. **Implemented (DP3-02).** | `ContactError`: unknown wallet; `invalid_argument` (an id, or a cursor this call did not issue, including one another query issued); `contact.self`; `identity.not_found` (not this wallet's) |
| `contact_pay_quote(identity, contact, credits, source)` | async | What paying `contact` `credits` from the `shielded` or `platform` balance costs (C-funding P1, P13): `credits` leaves the balance, `expected_duffs` is what the contact receives, about, with the fee estimate and the `PlatformOp` grant to ask for. No Max (M3). `core` is `invalid_argument` first (its payment is the `TxDraft`). Then the payee as `set_contact_recipient` checks it and the pair's lock, then the source. `shielded`: while `spends_available` is false `platform.unavailable` before any read (§7 item 111); the unshield's quote (`unshield_quote`'s withdrawal range and fee; `grant` asks for `credits` plus the fee, `expected_duffs` is the withdrawal's payout) and its refusals as `ContactError::Shielded` (item 101). `platform` (C5b, item 98): below address funds `platform.feature_off{platform_addresses}`; then one proved read of the payment account under rule 5, refused `credits.move_pending{id}` beside any Platform move that may still execute, and `platform.unavailable` when it is behind a nonce this wallet knows was used, read once more first, and planned as a withdrawal of `credits` whose fee source keeps three fee estimates (P8): `fee_credits` is the estimate, `grant.max_credits` the amount plus that band. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 90 s (`READ_BUDGET` past rule 5's 60 s wait); either is `platform.timeout`, never an unproved answer. **Implemented (C5-0; `shielded` C5a; `platform` C5b).** | `ContactError`: unknown wallet; `invalid_argument` (an id, a zero amount, not a contact, above the largest withdrawal); `contact.self`; `contact.ineligible`; `contact.channel_broken`; `contact.payment_locked`; `platform.feature_off`; `shielded`: `platform.unavailable` and the pool's codes (`shielded.not_active`, `shielded.not_synced`, `shielded.below_minimum`, `shielded.insufficient_funds`, `shielded.too_many_notes{notes, max, most}`); `platform`: `credits.move_pending`, `credits.withdrawal_out_of_range{min, max}`, `platform.insufficient_credits`, `platform.unavailable`, rule 5's `platform.context_unavailable` |
| `contact_pay(identity, contact, credits, source, note, grant, confirm_unrecorded, payee, accept_earlier)` | async | Refused as `check_payee` refuses, before the grant is used or an address taken; `payee` is the contact (`KnownPayee`, else `invalid_argument`), or `None` for the contact alone. Pays `contact` from the `shielded` or `platform` balance under `grant` (C-funding P2): `core` refused first, then the live payee check, the pair's lock (any source's) and rule 5 on the payee, then the source's gates; the grant's cap, the lease (`ContactPayFromBalance`, never a `ContactPayment` lease), the address reservation and rule 5's re-check, the claim, the reference, the payout row and the source record follow, in that order, before anything is signed (item 90). Every refusal before the reservation takes no address; every refusal before the lease keeps the grant. `note` stays in this wallet (M5). `shielded` pays as item 101 says. `grant` is the one issued for this payment (`bind_platform_grant`: the pair, `credits` and the balance), or the lease it was redeemed into: any other is `platform.grant_invalid`, unused, after the payee, the lock and rule 5. `platform` (C5b, item 98) pays one `ToContact` move: an address credit withdrawal to the pair's reserved DIP-15 address, the only Core script it can pay (no host input names it). `ContactPayOutcome.state` is `sent` once the withdrawal's document is proved, `not_sent` when it can never execute (the address back with the pair only when nothing was signed), else `pending` with the contact locked until the move's evidence settles it (`resolve_payment_lock`). A `contactPayFromBalance` lease pays once. **Implemented (C5-0; `shielded` C5a; `platform` C5b).** | `ContactError`: as `contact_pay_quote`; `invalid_argument` (an empty grant); rule 5's refusals (`platform.context_unavailable`, `platform.trust_mismatch`, `platform.signer_unavailable`); `platform.grant_exceeded`, `platform.grant_invalid` (a lease of another flow); for `shielded` `shielded.unrecorded_spend`, `shielded.pool_too_small` (only from a library that frees the notes; the contact stays locked), `shielded.spend_refused` (nothing sent), `platform.broadcast_unknown{artifact: reference}` (the contact stays locked), `platform.lease_expired` (a flow lease that paid its payout), `platform.unavailable` (no dispatch hook); for `platform` a definitive Platform refusal's code |
| `frequent_contacts(identity, limit)` | sync | The Pay screen's frequent strip (Android's rule): at most `limit` (clamped to 1–20) established contacts that are not hidden, the ones `identity` paid most often in the last 90 days first, then the ones that paid it most often; ties by the latest payment, then the id; none without a payment. In memory (the contacts read model and the history); while a writer holds the library's state it answers from the last view it read, empty before one. **Implemented (DP3-02).** | `ContactError`: as `contacts` |

### 2.6 Notifications

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `events(identity, cursor, limit)` | async | The bell, from `dp_events` (§5 "the feed"). `pending` is the identity's incoming requests, as `contacts`' `Requests` section has them (newest first, the same `ContactSummary`), on the first page only (`cursor` `None`). Then up to `limit` journal rows (clamped to 1–200) with an id below `cursor`, newest first, split into `new` (unread) and `earlier` (read); `next_cursor` is the last row's id while older rows remain, else `None`. Rows of a sender the identity currently ignores are left out (a local mute, as iOS); a hidden contact's are not (iOS, the only app with hidden contacts, filters neither its bell nor its notifications on it). Reads write nothing. Re-query on `Platform{Events}` and `Platform{Contacts}`. **Implemented (DP2-05).** | `PlatformError` (`identity.not_found` for an identity the wallet lacks, as `contacts`; `invalid_argument` for an id that is not Base58) |
| `unread_count(identity)` | sync | The bell count: the identity's unread rows, ignored senders' included only until `ignore` marks them read. From memory, the counts the changeset tap keeps: counted at the wallet's bring-up and after a `.dwbackup` import, recounted after every journal write and `mark_read`. Before the first count (a wallet with no bring-up yet) it answers 0 and starts it; a count signals `Platform{Events}` for each identity whose count moved. A hidden contact's events count. **Implemented (DP2-05).** | `PlatformError` (`invalid_argument` for an id that is not Base58) |
| `mark_read(identity, up_to)` | async | Marks the identity's unread events with id ≤ `up_to` read (the time is the call's), recounts and signals `Platform{Events}` when one changed; ids above `i64::MAX` mean all. Idempotent. `ignore` does the same for the ignored sender's events. It marks the rows of the wallet the call was admitted for: a removal waits for a mark in flight, and a call that outlives the wallet (removed, or reimported) marks nothing. **Implemented (DP2-05).** | `PlatformError` (`storage` when app.sqlite fails; `wallet_not_found` once the wallet it was admitted for is removed or reimported) |

### 2.7 Profile and avatars

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `profile(identity)` | sync | The profile of any identity from memory; `None` if none. One of the wallet's identities: its profile as `identities()` shows it (the same read, live or snapshot). Another user: the profile the contacts read model holds for it (§2.4, the library's cache of contacts' and senders' profiles), under the main identity first, then the others by index; `None` for a user the wallet holds nothing of. While a writer holds the state and no read has left a snapshot to answer from, `platform.unavailable`: re-query on the `Platform{Identities}` or `Platform{Contacts}` that follows. `updated_at` is `None` (the library keeps no `$updatedAt`). **Implemented (DP4-01).** | `PlatformError` (`invalid_argument` for an id that is not Base58) |
| `profile_limits()` | sync | The `maxLength` of the `profile` document's `displayName` and `publicMessage` in the DashPay contract the library bundles: 25 / 140 at the pin (§1). Reads no wallet and never the network. **Implemented (DP4-01).** | `PlatformError` |
| `prepare_avatar(src)` | async | Fetches or decodes `File{bytes, crop}`, `Url{url}` or `Gravatar{email}`, re-encodes to PNG and returns a candidate with a preview (DASHPAY §3.8). `Url` and `Gravatar` (the trimmed, lower-cased address's MD5, as Android) are fetched now through the guard (DP4-02 design: `https` on 443 only, every address of every hop public, at most 3 redirects, 5 MiB, 10 s; PNG, JPEG or GIF sniffed from the bytes, at most 4096 px a side); the candidate's hash is the library's of the bytes fetched and its fingerprint the mobile wallets' dHash of them (DP4-03 D27). A `File` is cropped, re-encoded to a PNG of at most 512 px a side, and hashed as that PNG; it `needs_upload`. A candidate is the wallet's, lives 30 minutes in the session, and the session keeps 16 per wallet (DP4-02 D27). Fetched even while "Load contact pictures" is off (the user asked for it). **Implemented (DP4-02).** | `AvatarError` (`invalid_argument` for a URL the guard's form rules refuse, or a crop outside the picture; `avatar.fetch_failed` for a non-public address, a status other than 200 or a network failure) |
| `avatar_upload_available()` | sync | An Imgur client id is configured: `false` until B1 (DP4-02 D2). **Implemented (DP4-02).** | `AvatarError` |
| `upload_avatar(candidate)` | async | Uploads a `File` candidate to Imgur; returns its URL and sets the candidate's `url`. Until B1: `avatar.upload_unconfigured` for a `File` candidate of this wallet. **Implemented (DP4-02).** | `AvatarError` (`invalid_argument` for an unknown or expired candidate, another wallet's, or one with a URL already) |
| `update_profile(identity, edit, grant)` | async | Publishes the whole new profile (`None` clears a field) as the identity's `profile` document: a replacement at the next revision when Platform holds one, else a creation. Each text is trimmed and an empty one clears its field; a text longer than its limit (`profile_limits`, counted in Unicode scalar values) is `profile.too_long{field, length, max}`. The avatar fields are kept (`Keep`), removed together (`Remove`), or set together (`Set{candidate}`: the candidate's URL, hash and fingerprint, DP4-02); a `Set` naming an unknown or expired candidate, another wallet's, or one without a URL is `invalid_argument` before any network read. Every field of Platform's document the edit does not own (the avatar on `Keep`, the v2 contract's payment-address fields) is carried over. An edit that leaves Platform's document as it is (or sets nothing where there is none) is `Ok` with nothing sent and the grant unused. An edit with a `baseline` (what `profile` showed when the user began it) whose profile is not what `profile` shows of Platform's document now (`updated_at` aside) is `profile.conflict{current}`, with that profile (`None`: Platform holds none), and the cache follows Platform; without a baseline the edit replaces whatever Platform holds. One that would leave the document no field is `profile.empty`. When the `profile` type of the DashPay contract Platform runs (fetched, proved) has a property the bundled contract lacks or types otherwise, or Platform has no such type, the write would drop or reshape a field it parsed with the bundled type: `profile.unsupported_contract`. Then, before the grant is redeemed, as `send_request`: the identity's proved balance below the quote (`DOCUMENT_10K_CREDITS`, `grant_request(UpdateProfile)`'s bound) is `platform.insufficient_credits`, a grant capped below it `platform.grant_exceeded`, a lease of another flow than `ProfileEdit` `platform.grant_invalid`, no `HIGH` or `CRITICAL` authentication key the vault holds that may sign a profile now `identity.keys_missing` (one bound to another contract or another DashPay document type, a group-bound one, an expired or a disabled one may not; one with no budget or expiry is chosen before one with them, as the library's `usable_authentication_key`, item 50). A watched identity (no index) is `invalid_argument`. The document is signed by that one key under a call permit charged the quote; a write that failed after signing is read back, and succeeds if Platform holds the new document. On success the library's cached profile is the new one, signalled `Platform{Identities}`. The write runs under the identity's write lock (§2.4). Contacts see the change on their next DashPay pass: the engine expires the library's contact-profile cache at session open and after every pass that fetched it, so every pass fetches the contacts' profiles (item 50). **Implemented (DP4-01).** | `PlatformError` |
| `tip_addresses(identity, username)` | async | Reads the proved profile and returns its revision and any public Core, Platform and shielded payment addresses. If the caller supplies a username, verifies its current owner against the identity. Requires the DashPay v2 profile fields (Platform PV14 or later). Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 30 s (`READ_BUDGET`); either is `platform.timeout`, never an unproved answer. | `PlatformError` |
| `preview_tip_address(identity, kind)` | async | Previews a fresh address for the selected Core, Platform or Shielded tip kind without publishing it. The address is reserved or bound by the later profile update, and Shielded reads are bounded by the interactive read budget. Core is `gap_limit` when every receiving address inside the gap limit is handed out. | `ShieldedError` |
| `update_tip_address(identity, change, grant)` | async | Publishes or removes one payment address under the profile write lock with an `UpdateProfile` grant. Preserves the other fields. A changed document or revision gives `profile.conflict`. Publishing requires the wallet’s current receive address or the identity’s own shielded tip address. The contract and empty-profile checks of `update_profile` apply. A regular profile edit that carries payment fields forward also requires a verified profile read. | `PlatformError` |
| `unowned_tip_addresses(identity)` | async | The payment addresses the wallet's own `identity` publishes that are not this wallet's, with the profile's revision; all `None` when every one is. Checks the profile the last sync cached first and answers from it when nothing stands out; otherwise only what a proved read of the profile shows now counts. An address is the wallet's when one of its accounts holds it or its keys give it within 1,000 addresses past the pool (Core receiving, Platform payments), or when the viewing key of the Shielded account or of one of its identities' tip accounts recognises it. An address the wallet cannot judge yet (Core not caught up, the vault locked) is left out. | `PlatformError` |
| `replace_tip_addresses(identity, changes, grant)` | async | `update_tip_address` for several kinds in one profile update, all at the same revision. An empty list is `invalid_argument`. | `PlatformError` |
| `avatar(identity, size)` | async | The thumbnail (`Small` 128 px, `Large` 256 px PNG) of a contact's or an own identity's avatar, verified against its profile: the SHA-256 of the bytes fetched is `avatarHash` (the fingerprint then not compared, DP4-02 D6, D32), or else the mobile wallets' or the library's dHash of the picture is within 4 bits of an `avatarFingerprint` with at least 8 bits set and 8 clear, the host's re-encoding of the picture published (DIP-15's fingerprint case, DP4-02 D42); a picture that does neither is `avatar.hash_mismatch` (show initials). Another user's is read only while they are an accepted contact of one of the wallet's identities and hidden by none (DP4-02 D44), else `None` without any read. The profile is the one `profile` shows; for a contact held without one, Platform's `profile` document, kept 10 minutes. `None` if there is no avatar. The URL's outcome is cached (`dp_avatar`, thumbnails in `avatars/` written through the directory's descriptor) and a failure or mismatch is not fetched again for 10 minutes; a profile whose hash or fingerprint is malformed is `avatar.hash_mismatch` without a fetch. While "Load contact pictures" is off, another user's is `None` without any read, and an own identity's comes from the cache only (`None` when nothing verified is cached). The contact and user records carry no image, so this call serves them. (#3242) A close ends the read, the profile's or the picture's: nothing of a cut fetch is recorded and the call is `network_not_open`. **Implemented (DP4-02).** | `AvatarError` (`invalid_argument` for an id that is not Base58; `avatar.fetch_failed`, `avatar.too_large`, `avatar.unsupported` as the fetch failed; `platform.unavailable` when Platform cannot be read for a contact's profile; another user's is `None` while a writer holds the state and no snapshot answers, and the `Platform{Contacts}` that follows says to ask again; `wallet_not_found`) |
| `NetworkSession.load_contact_pictures()` | sync | "Load contact pictures" (DASHPAY §3.8; DP4-02 D17): `true` unless turned off. Read from memory; stored per network in app.sqlite; off for the session when the stored value cannot be read at open. **Implemented (DP4-02).** | `PlatformError` |
| `NetworkSession.set_load_contact_pictures(on)` | async | Stores the toggle and applies it at once: off, `avatar` reads no other user's picture and fetches nothing (own identities from the cache only), from the moment the call returns, for reads already running too (they have ended by then, name lookups included; D33, D36, D39): no request or name lookup for an avatar host starts after it returns. Platform transport work an avatar read already queued may still connect to the session's configured DAPI nodes, and its answer is discarded (DP4-02 D41). An `avatar` call checks the toggle a last time before it answers: one that finds an off published since its read began answers `None` for another user's picture, so a contact picture is returned after the off returns only if it had passed that check before (DP4-02 D40). `prepare_avatar` still fetches. Calls at once apply in turn, and the session holds the value stored last (D34), a call dropped mid-way included (D37). **Implemented (DP4-02).** | `PlatformError` (`storage` when app.sqlite fails) |

### 2.8 Credits

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `cost_table()` | sync | The credit costs of the DashPay actions at the network's protocol version, for "≈ N contact requests" and the low-credit warnings (§5 `CostTable`, §7 item 44). The table is the network's: it reads no wallet. Refused only when the SDK's protocol version is one this build does not know (`internal`). **Implemented (DP1-06).** | `CreditsError` |
| `top_up_quote(identity, duffs)` | async | The fee bound and total in duffs, the credits a top-up of `duffs` buys, an estimate that errs low as far as measured (`duffs × credits_per_duff` less the table's `top_up_fee`; Platform's metered charge was far below it on testnet, §7 item 46), and the `grant` to ask for (`max_duffs` = the total, no credits). Refuses an identity that is not the wallet's (`identity.not_found`), below `top_up_min_duffs` (`credits.below_minimum{min}`), an identity with a top-up not applied yet (`credits.top_up_pending{txid}`), above the spendable balance (`credits.funding_insufficient{needed, available, held, held_reason}`), and a refusal under the funding policy (`credits.coins_locked`). An earlier unresolved funding of this identity also refuses the quote with `platform.broadcast_unknown{artifact}` or `platform.will_be_sent{artifact}`. Until the dispatch journal is read it is `platform.unavailable` (retry). **Implemented (DP1-06).** | `CreditsError` |
| `top_up(identity, duffs, grant)` | async | Funds the identity from the Core balance: an asset lock of `duffs`, then Platform's IdentityTopUp from it (§7 item 44). The quote's refusals and the funding step's (below), checked under the identity's write lock before the grant is redeemed, so a refusal keeps the grant. Held back as a registration is: SPV not caught up is `platform.context_unavailable`; the bring-up running, not run, or its identity discovery incomplete or failed is `platform.unavailable`, and the call has it run again (§7 item 46); identities waiting for an unlock is `platform.signer_unavailable`. A grant whose funding cap is below the quote's total is `platform.grant_exceeded` before it is redeemed, so a smaller top-up can still use it. Until the dispatch journal is read the call is `platform.unavailable` (retry). Then the money-move gate (item 55): with the fallback latch set, an identity whose record does not match waits to verify, or is `platform.context_unavailable` (`platform.trust_mismatch` on a mismatch), the grant left unused. Once the lock is funded the call returns `TopUpOutcome{txid, state}`: `Applied{credits_added, balance}`, `ConsumptionUnknown{balance}` (Platform answered "already consumed", which nothing proves: nothing added now, and the lock stays pending), `ProofWaiting` (no InstantSend lock in its window), or `NotApplied{error}` (the apply failed); nothing is lost in the last three (`pending_top_ups`, `resume_top_up`). A funding whose outcome is unknown is `platform.broadcast_unknown{artifact}` with the funding step `topup/<index>-<k>/funding` (`dispatch_status`), and every later top-up of the identity is refused the same until that step settles. `grant` may be a `TopUp` lease id. **Implemented (DP1-06).** | `CreditsError` |
| `pending_top_ups()` | async | The wallet's top-up locks Platform has not taken as far as the wallet can prove (in flight, proved and not applied, or funded by a top-up of this wallet and final with its consumption unknown; and one an earlier install of the seed sent, this app or an official mobile one, once Platform's proved state shows it unused: a background check reads each such lock, signs nothing, and drops one proved used for good), by identity index: txid, identity, duffs, whether the lock has its proof, `consumption_unknown` (§7 item 44) and `proved_unused` (Platform proved it unused in this session, which overrides an unproved answer a call gave before). Until the dispatch journal is read it is `platform.unavailable` (retry), never a list that cannot tell the wallet's own locks apart. **Implemented (DP1-06).** | `CreditsError` |
| `stuck_top_up_fundings()` | async | The wallet's top-up funding steps whose outcome is unknown (`MaybeSent`) or still being recorded (`WillBeSent`), the steps `top_up` refuses with `platform.broadcast_unknown` or `platform.will_be_sent`, ordered by identity index then attempt: the step `topup/<index>-<k>/funding`, the identity index, the identity id when the wallet holds that index, and the state (§7 item 54). A step leaves the list once its outcome settles, which for Repair's `resolve_stuck_funding` is when its self-spend is ChainLocked (`DispatchResolved`); until then it stays listed. Until the dispatch journal is read, or while a top-up step's marker cannot be read by this build, it is `platform.unavailable` (retry): a list without that step would hide what refuses the top-up. **Implemented (DP1-10).** | `CreditsError` |
| `resume_top_up(txid, grant)` | async | Applies the tracked top-up lock `txid`, waiting up to 30 s for its proof first (a lock not yet sent is sent again; one a funding call of this process is still recording is `platform.will_be_sent`); the outcome as `top_up`'s. A lock the library holds applied (Platform's proved apply), or that Platform refuses as taken and its proved state shows used, reads `AlreadyApplied` with the balance read again; any other, a resolved or historical one too, is applied again (Platform takes a lock once). The grant is redeemed only for the apply, so `AlreadyApplied`, `ProofWaiting` and `platform.will_be_sent` keep it. The apply signs with the lock's one-time funding key, which only a grant with a funding budget unlocks: the grant needs `max_duffs` ≥ 1, none of which is spent. Tools ▸ Repair "Finish transfers" (`finish_asset_locks`) also applies every proved top-up lock, under its grant. **Implemented (DP1-06).** | `CreditsError` |
| `resolve_top_up(txid)` | async | The user's resolution of the pending top-up lock `txid` that has its proof (they saw its credits arrive): a `consumption_unknown` one, or one a resume answered `ConsumptionUnknown` before its ChainLock let the library mark it final. Recorded in the dispatch journal, so it no longer pends nor blocks the identity's top-ups, across restarts, a removal and import of the wallet, and whatever status the library moves the lock to. Platform's proved state of the lock decides: one it shows unused is `credits.top_up_pending{txid}` and keeps pending, and without a proved answer it is `platform.unavailable`. A pending lock Platform took settles itself once the background check reads it, so this is seldom needed. Any other txid (unknown, without a proof, applied or resolved) is `invalid_argument`; until the journal is read, or when its write fails, `platform.unavailable`. Needs no grant. **Implemented (DP1-06, Sol r1).** | `CreditsError` |
| `withdraw_quote(identity, amount)` | async | What a withdrawal takes and pays out at the network's protocol version (§7 item 62): `credits` taken, `fee_credits` (the fee reserve: dpp's minimum fee for a withdrawal, or a bound on the fee Platform meters if higher; Platform charges what it meters, at most this), `expected_duffs` (Platform's own conversion of the withdrawal document: the credits in duffs, less the asset unlock's Core fee from protocol version 14), and the `grant` to ask for (`max_credits` = `credits + fee_credits`, no duffs). `All` is the balance less the reserve, in whole duffs, at most Platform's maximum. Refuses an identity that is not the wallet's (`identity.not_found`) or that it only watches (`invalid_argument`), an amount outside Platform's range, raised so the payout is no dust (`credits.withdrawal_out_of_range{min, max}`), an amount above the balance less the reserve, or `All` below the least withdrawal (`platform.insufficient_credits{needed, available}`), and a protocol version that takes no withdrawals (`invalid_argument`). **Implemented (DP6-02).** | `CreditsError` |
| `withdraw(identity, to, amount, grant)` | async | Withdraws to `to`, a P2PKH or P2SH address of the network (anything else `invalid_argument`), at Core fee rate 1 with pooling `Never`. `grant` is the one issued for this withdrawal (`bind_platform_grant`: the identity, `to` and `amount` as asked), else `platform.grant_invalid`, unused, before anything is read. The money-move gate first (item 55, as `top_up`), then under the identity's write lock the quote's refusals against the balance read again, then the grant (`platform.grant_exceeded` below the quote's `max_credits`; no lease: one names no payment), and a CRITICAL ECDSA TRANSFER key the vault holds (`identity.keys_missing{transfer}`), and the identity's earlier unconfirmed withdrawals and transfers, all before the grant is redeemed. Those are stored with the wallet before they are sent (the wallet's `platform_identity/unconfirmed/<identity>/<nonce>` setting, in no backup; a write that can't be stored is `storage` and not sent), so a restart keeps them, and so does a restore over what is left of the wallet. Removing the wallet, or entering its phrase on another device, loses them. Each is decided at least as recent as the nonce read (from further back: `platform.unavailable`): its document there, or a transfer's own effect, is `credits.withdrawal_landed{artifact}` naming it (a transfer only if nothing else signed at the nonce can have run there; of two of the same amount to the same address, either); with its nonce used and nothing shown, it did not run if that is proved (a transfer's address at the same nonce without its credits; a missing document never proves it: Platform lets an identity delete that of a complete withdrawal), and else it can't be told, `credits.earlier_withdrawal_unknown` or, with a transfer or an unreadable record there, `credits.earlier_unknown`: once in a session, nothing signed, and the next call goes on. One that went through for its own call is marked so before that call is answered, and goes once the caller says its answer is delivered and its nonce is known to be used, until when it stays and says that it was told (§7 item 93; dwcli, `Undelivered::delivered`, once the line is written and flushed; the page, `withdrawal_delivered`, once it has the answer, whose `receipt` names this one write): one still there after a restart was maybe never seen, and the next call, whatever it asks for, is `credits.withdrawal_landed{artifact}` naming it, once in each start until a later write is stored, also where Platform's answer is from before it and shows its nonce open (a transfer then waits for a current answer first, where the nonce is kept as used). A change of the identity's keys that this session signed less than ten minutes ago and that no read shows used yet is `credits.move_pending` first, nothing signed and the grant unused; after that the withdrawal takes its nonce, as only one of the two can execute. It signs dpp's own transition with that key, at the unconfirmed one's nonce while Platform would take it (D24), else at the still open one of a Disconnect that is retired or was signed more than ten minutes ago, and returns, `Undelivered`, `WithdrawOutcome{credits, expected_duffs, remaining_credits, withdrawal}`: the proved balance after, at least the amount below the one read under the lock, and the withdrawal document's id. Any other answer reads back the documents signed at its nonce with their amounts: this one's is the outcome with `remaining_credits` from the answer, if any; an earlier one's is `credits.withdrawal_landed{artifact}` (this one sent, its grant spent, never to execute); none leaves a refusal Platform answered with its consensus error as that refusal, and anything else (a wait with no cause, a transport error, a CheckTx refusal of a resend, a balance that did not drop) as `platform.broadcast_unknown{artifact}` with the document id, never retried. **Implemented (DP6-02).** `all` is for quotes only: everything is withdrawn as `quoted_all{credits, max_credits}`, the quote's amount and grant cap; when it comes to anything else against the balance read again, more or less, it is `credits.quote_changed` before the grant is redeemed. | `CreditsError` |
| `withdrawals(identity)` | async | The identity's withdrawal documents on Platform (`identityRecent`), the most recently updated first, at most 20: id, credits, `expected_duffs`, the address paid, `WithdrawalStatus` and the document's times (§5). Re-read on `Platform{Credits}`; a queued withdrawal moves on Platform's schedule, so the host also re-reads while one is not `Complete`. **Implemented (DP6-02).** | `CreditsError` |
| `withdrawal_delivered(receipt)` | async | The caller has the answer with `receipt` (`Undelivered::with_receipt`): deletes the record that this withdrawal or transfer went through. The receipt names the identity, the nonce and the write; a record of another write, or one not marked as gone through, stays, and a second call does nothing. What is no receipt is `invalid_argument`. Reads and signs nothing, so a locked wallet takes it. A call that never comes changes nothing in this session: a further withdrawal goes on, and the next start tells this one once. | `CreditsError` |
| `withdraw_to_platform_quote(identity, amount)` | async | Off on mainnet: `platform.feature_off{feature: "identity_to_platform_addresses"}` first (until #3443), then `platform_address_sends` where that flag is off, before any read, grant or write (§7 item 106). What moving `amount` of the identity's credits to the wallet's own Platform address takes (§7 item 93; C-routes D-C6): `credits` (what the balance loses and the address gains), `fee_credits` (the reserve: the larger of dpp's minimum fee for the transition with one recipient and a bound on the fee Platform meters, the `identity_update` minimum and the withdrawal's identity operations plus one new address entry's stored bytes at the version's rates, processing doubled; Platform charges what it meters, at most this), `to` (the wallet's Platform receive address, as `platform_receive_address`) and the `grant` (`max_credits` = `credits + fee_credits`, no duffs). `All` is the balance less the reserve. Refuses an identity that is not the wallet's (`identity.not_found`) or that it only watches (`invalid_argument`), a protocol version below address funds (`platform.feature_off{feature: "platform_addresses"}`), an amount below the version's `min_output_amount` (`credits.withdrawal_out_of_range{min, max}`, `max` the balance less the reserve), an amount above that or `All` below the least (`platform.insufficient_credits{needed, available}`). **Implemented (C6a-1).** | `CreditsError` |
| `withdraw_to_platform(identity, to, amount, grant)` | async | Off on mainnet: `platform.feature_off{feature: "identity_to_platform_addresses"}` first (until #3443), then `platform_address_sends` where that flag is off, before any read, grant or write (§7 item 106). Moves `amount` to `to`, one of the wallet's own Platform addresses (the payment account's derived ones; anything else `invalid_argument`), with dpp's `IdentityCreditTransferToAddressesTransition` (one recipient, no fee increase). As `withdraw`: the money-move gate, then under the identity's write lock the quote's refusals against the balance read again, then the identity's nonce (below), the grant or `Withdraw` lease (`platform.grant_exceeded`, `platform.grant_invalid`) and a CRITICAL ECDSA TRANSFER key the vault holds (`identity.keys_missing{transfer}`), all before the grant is redeemed. **The nonce is `withdraw`'s** (one stored record of both, decided the same way with the same refusals): of an unconfirmed withdrawal or transfer and the next write at most one executes. For ten minutes after a transfer of the identity that may still execute was signed this call is `credits.move_pending{id}`, `id` that transfer's transition hash; after them it signs at its nonce, as a withdrawal does at once. Before signing, `to`'s proved credits are read, at least as recent as the nonce's read (from further back three times: `platform.unavailable`, nothing signed). The write is in that record before it is broadcast. **The outcome is the transfer's own effect** (#994), read after the broadcast: the identity's proved nonce, at least as recent as the read under the lock, which Platform no longer takes, is necessary and never enough (any write of the identity uses it, another device's included); the transfer executed when `to`'s proved credits, read at least as recent as that nonce read, are at least the amount above the read before signing and the identity's proved credits at least the amount below the read under the lock: `WithdrawToPlatformOutcome{credits, to, remaining_credits, transition}` (`remaining_credits` the proved balance the answer carried, shown only; `transition` Platform's hash of the transition, hex SHA-256). A withdrawal signed at the same nonce whose document reads back decides for itself: `credits.withdrawal_landed{artifact}` naming it. The nonce no longer taken with no effect shown is `platform.broadcast_unknown{artifact}` naming the transition hash: nothing signed there can execute any more, so the next transfer signs past it (a later spend from `to` or top-up of the identity can hide an effect; never shown, it is never claimed). Otherwise (the nonce still taken, every read older than the one under the lock, or a failed read) a refusal Platform answered with its consensus error is that refusal and anything else `platform.broadcast_unknown{artifact}` naming the transition hash, never retried. Platform's CheckTx refusals (a fee or balance shortfall, a disabled key, a reserve short of Drive's estimate) reach the engine as no answer, so they are `platform.broadcast_unknown` too. **Either way the transfer stays in the record** until its nonce is used, over a restart too. No answer decides, and no balance alone. **Implemented (C6a-1).** Everything as in `withdraw`: `quoted_all`, else `credits.quote_changed`. | `CreditsError` |
| `top_up_from_platform_quote(identity, amount)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build): `platform.feature_off{feature: "platform_address_sends"}` there first, before the identity, any read, grant or write; on mainnet otherwise as on every network since its funds review (§7 item 96). What topping the identity up with `amount` (`WithdrawAmount`) of the Platform addresses' credits takes (§7 item 96; C-routes D-C3, C3-2, C3-3). Refuses an identity that is not the wallet's (`identity.not_found`) or that it only watches (`invalid_argument`), and a protocol version below address funds (`platform.feature_off{feature: "platform_addresses"}`). Then one proved read of the payment account's addresses with rule 5 as `move_to_core`'s (`platform.context_unavailable`), and the hold: any move, send or top-up that may still execute (`Pending`, or `Failed` by height, its nonces not yet taken) is `credits.move_pending{id}`, since a top-up signs no other record's terms. The plan is the input-0 planner's (item 88): dpp's `IdentityTopUpFromAddressesTransition` fixes the fee on input 0 (`DeductFromInput(0)`), so input 0 is the first funded address in `PlatformAddress` order whose balance is above the reserve, and keeps it unclaimed; the reserve is the larger of three times dpp's `calculate_min_required_fee` for the plan's inputs (the top-up's base cost and the per-input cost; the band platform-wallet keeps for a transfer's fee input) and the top-up's metered bound for them (`credit_costs::top_up_metered_bound`), as the band alone is below what Platform meters. The claims total the amount: a later input's short last claim borrows from the one before. An amount that plan refuses is taken from the largest address alone when it holds the amount and the reserve for one input. `All` is the usable balance less the reserve. Every claim is at least `min_input_amount` and they total at least `min_identity_funding_amount`, else `credits.send_out_of_range{min}`; more than the usable balance less the reserve is `platform.insufficient_credits{needed, available}`. `TopUpFromPlatformQuote{credits, fee_credits, debit_credits, inputs, grant}`: `credits` what the identity gains (the claims); `fee_credits` dpp's estimate; `debit_credits = credits +` the most the fee can take: a bound on the fee Platform meters for the plan's inputs (`credit_costs::top_up_metered_bound`); Platform takes only the fee it meters, from what input 0 keeps when the top-up executes, so while the bound holds the top-up takes no more (#2276): the grant's cap, shown as "Total, up to"; `inputs` each address (bech32m) with its claim, input 0 first; `grant` `{max_duffs: 0, max_credits: debit_credits}`. Reads only. **Implemented (1.0 C3a).** | `CreditsError` |
| `top_up_from_platform(identity, amount, fee_input, grant)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build): `platform.feature_off{feature: "platform_address_sends"}` there first, before the identity, any read, grant or write; on mainnet otherwise as on every network since its funds review (§7 item 96). The top-up: an address move to the identity (§2.12's model, `MoveKind::ToIdentity`), under a `PlatformOp` grant or a `PlatformAddressMove` lease (another flow's lease is `platform.grant_invalid`). `fee_input` (`Option<PlatformAddressRow>`) is the quote's input 0: a plan whose input 0 is another address or claims another amount of it is `credits.quote_changed`, as a send's fee source (a fee input that is not a Platform address is `invalid_argument`); `None` signs the submit's own plan. The quote's identity refusals, then the money-move gate on the identity (item 55, as `top_up`), then the identity's write lock, then address funds (`platform.feature_off`), then under the Platform move lock (lock order: identity write lock, then the move lock) `move_to_core`'s one proved read with rule 5, the hold (a `Pending` record, or any record that may still execute, is `credits.move_pending{id}`), the quote's plan, its fee input and the grant's cap (`platform.grant_exceeded`), all before the grant is redeemed. The record (the inputs at their proved nonce + 1, the claims, `to` the identity in base58) is written `pending` and read back before anything is signed; dpp's transition is built at those nonces, checked and signed by the payment addresses' keys at the version planned at, and the SDK broadcasts those bytes (as `move_to_core`'s, #793; never the library's call that fetches its own nonces). Before the grant is redeemed it runs `move_to_core`'s structure pre-check on the top-up transition; refused there, nothing is recorded or signed. After its signature no error releases it, a node's structure or signature error included (#471). It settles as a move does: `Done` once a proof shows every input at or past its signed nonce, `Failed` by height and still holding, groups as moves'. The identity's proved balance in the answer is `balance`, shown only: the transition's proof does not bind execution. A record `Failed` by height may still execute, so only a `move_to_core` that signs exactly its inputs at its nonces may follow it (C3-9), and of the two the exit's withdrawal document, read by id (derived from the first input's signed nonce, its address and the payout script) at or above the height the nonces were proved taken, decides: present, the exit is `Done` and the top-up `Failed`; absent, the top-up is `Done` and the exit `Failed`; unread, both keep holding. Never `Replaced`. That exit is also the way out of a fee Platform meters past what input 0 kept (Drive refuses it unpaid and the transition stays valid). `TopUpFromPlatformOutcome{id, credits, fee_credits, state, may_land, balance}`: the record's id (its `toIdentity` activity row), what the identity gains, the fee the inputs' proved balances show once done, the state, whether it may still execute (it then holds the next move), and the answered balance. An unknown outcome is `state: Pending`, no error. The identity's balance is re-read when the call returns (`Platform{Credits}`). **Implemented (1.0 C3a).** Everything as in `withdraw`: `quoted_all`, else `credits.quote_changed`. | `CreditsError` |

### 2.9 Link stash and invitations (on `NetworkSession`)

Per network, not per wallet: a link may arrive before any wallet exists (F18, "Paste invitation link" on the welcome
screen), and the vault is per network. The stash (DP5-01, design `docs/design/DP5-01-link-intake.md`) keeps payment,
contact and invitation links, as the engine classifies them: one file per link in the vault directory's `links/`,
sealed to a key derived from the vault's DEK (sealable while locked, readable once unlocked, also mixing-only). Before
a vault exists (`NoVault`) a link is a 0600 file in the clear; it is sealed, the ids unchanged, when the vault is
created, unlocked or recovered (DASHPAY §2.9, last row). At most 16 links of up to 4096 bytes (a full stash drops its
oldest payment or contact link first); payment links live 7 days, the others 30; the same link again is the same
entry. The invitation of an open claim row is held (item 64): neither its time to live nor the eviction removes it,
and a stash full of held entries refuses a new link (`invalid_argument`). A held entry is not forgotten (`forget_stashed_link` and
`forget_invitation` refuse it, `invalid_argument`) nor dropped as a duplicate; the claim lets it go when its row ends. No call quotes a link in an error.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `NetworkSession.stash_link(link)` | async | Keeps a payment (with an address), contact or invitation link and returns its `StashedLink` (the existing one for the same link). Any other text, an empty one or one over 4096 bytes is `invalid_argument`. Works in every lock state, except that once a vault exists nothing is kept in plaintext: with neither the data key nor a valid stash public key (a vault locked since before DP5-01 and not unlocked since) it is `platform.signer_unavailable` and nothing is written (item 56). | `PlatformError` |
| `NetworkSession.stashed_links()` | async | The stashed links, oldest first, as `StashedLink`s without their text; expired entries are deleted first. Works locked: the replay after a restart, onboarding or an unlock. | `PlatformError` |
| `NetworkSession.take_stashed_link(link_id)` | async | A payment or contact link's text, once, as `TakenLink::Link`: the entry is deleted before it returns; `None` when it is gone (taken, expired, unreadable). An invitation is `TakenLink::Invitation` in every lock state: never handed back nor opened, and it stays. Otherwise a locked vault is `platform.signer_unavailable` and keeps the link; a malformed id is `invalid_argument`. | `PlatformError` |
| `NetworkSession.forget_stashed_link(link_id)` | async | Deletes a stashed link of any kind without opening it: the user dismissed it. Works locked; an id the stash no longer has is `Ok`; a malformed id is `invalid_argument`. | `PlatformError` |
| `NetworkSession.stash_invitation(link)` | async | `stash_link` for an invitation link only; returns the id. Anything else is `invitation.invalid`, and the error never quotes it. | `InvitationError` |
| `NetworkSession.invitation_status(link_id)` | async | `Valid{inviter, funding_duffs, contested_allowed, expires_at}`, `Claimed`, `Invalid{reason}` or `Expired`, from the stashed link, which stays stashed. Works before any wallet exists. `Invalid`: `Malformed` (the link does not parse, or its funding transaction is not an asset lock paying the voucher key, or its islock does not lock it), `WrongNetwork`, `AssetLockNotFound` (DAPI has the transaction in neither byte order after five tries 3 s apart). `Claimed`: an identity exists at the claim's id; one-way, so a lock spent another way still reads `Valid` and the claim reports it. `Expired`: the stash no longer has the id (the link itself never expires). `funding_duffs` is the voucher's credit output; `contested_allowed` is `funding_duffs ≥` the contested lock at the network's protocol version (0.25 DASH before 14, 0.15 DASH from it; §7 item 68), read with one proven refresh. `inviter` is the identity DPNS holds the link's `du` for, with its DashPay profile, never the link's own display name or avatar; `None` without a `du` or a DPNS name. A DPNS or transport failure is the call's `platform.*` error. A sealed entry while locked is `platform.signer_unavailable`; another kind of link `invitation.invalid`; a malformed id `invalid_argument`. | `InvitationError` |
| `NetworkSession.pending_invitations()` | async | The ids of the stashed invitation links, oldest first: the replay after a restart or after onboarding (DP5-01). | `InvitationError` |
| `NetworkSession.forget_invitation(link_id)` | async | Deletes a stashed invitation: the user dismissed it, or the claim finished. An id the stash no longer has is `Ok`; one of another kind of link is `invitation.invalid`; a malformed id is `invalid_argument`. | `InvitationError` |

**Done (DP5-01, Contract-Version 30, item 56):** `stash_link`, `stashed_links`, `take_stashed_link`,
`forget_stashed_link`, `stash_invitation`, `pending_invitations` and `forget_invitation`. **Done (DP5-02,
Contract-Version 36, item 63):** `invitation_status`, and the claim as `start_registration`'s `Invitation` funding
(§2.2); decisions in `docs/design/DP5-02-invitation-claim.md`. **DP5-03 (Contract-Version 37, item 64):** the
request's opt-out, the row's `invitation`, and the stash's holds; decisions in `docs/design/DP5-03-claim-screen.md`.

### 2.10 Facade

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `NetworkSession.dashpay(wallet_id)` | sync | A new handle for the wallet (§0). **works** | — |
| `wallet_id()` | sync | The wallet the facade is bound to. **works** | — |

### 2.11 Flows, grants and the dispatch journal (`flows.rs`; E0-04 design rev2 §16)

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `NetworkSession.begin_flow(wallet_id, flow, grants, source)` | async | Redeems every grant id into one lease for `flow` (E0-04 `begin_lease`) and returns the lease id, which the calls of that wallet accept as their `grant` for the purposes the lease carries (§1). Waits while a lock drain runs. A lock that lands meanwhile is `platform.cancelled` (`lease.locked`); ask again. `source` is the payment's (C-funding P15): `AcceptAndPay` with `None` or `core` is the Core payment as before; `ContactPayFromBalance` redeems a `PlatformOp` grant issued for such a payment (else `platform.grant_invalid`): with `shielded` into a lease of the shielded spend key, with `platform` (C5b) into a lease carrying the payment account's address signer alone, which pays that payment; a grant issued for a payment opens no other flow; `AcceptAndPay` with `shielded` or `platform` are `platform.feature_off` until that source lands, with every grant kept; a source on any other flow, `core` or none on `ContactPayFromBalance` is `invalid_argument`. | `PlatformError` |
| `NetworkSession.end_flow(lease)` | sync | Releases the lease; idempotent. The session holds the lease from `begin_flow` until `end_flow` or the idle reaper; naming it in a call never ends it. In-flight hand-offs finish first (E0-04 §4.1). | `PlatformError` |
| `NetworkSession.leases()` | sync | The live leases as `LeaseView`s (E0-04 §4.6): flow, state, own key and its seconds left, `funds_committed`, budgets, permits in flight, and whether a library call of the flow runs (which picks the copy, E0-04 §16.10). Re-queried on E0-04's `LeaseChanged` (§6). | `PlatformError` |
| `grant_request(identity, action)` | async | The `GrantRequest` for one write that has no quote of its own: `send_request`, `accept_request`, `register_name`, `update_profile`, `set_private_details` (publishing), `enable_dashpay_keys`, and the §2.16 marketplace writes (`MarketplaceWrite` for `set_name_price`, `delist_name` and `transfer_name`: one document transition's reserve; `MarketplacePurchase { price }` for `purchase_name`: the price plus that reserve, the same bound the write's permit is charged; Platform takes the price and the fee it meters). `GrantAction` carries no payload except the label and the purchase price, so the request is a worst-case bound for the action, which the engine budgets against (E0-04 owns enforcing it). The other actions get E0-04's per-action credit bound (`flows.rs`, no duffs) until DP1-06's cost table. `RegisterName` is DP1-03's quote: no duffs, credits for the estimated fee bound plus the label's fund to join at the contest's current size; until DP1-06 and E0-04's accounting the fee part is an estimate, not a ceiling the engine enforces. | `PlatformError` |
| `dispatch_status(artifact)` | async | What the engine knows about a handed-off artifact: a txid, a state-transition hash, or a funding step id (`registration/<draft>/funding`, `topup/<id>/funding`), as `broadcast_unknown{artifact}` and `will_be_sent{artifact}` carry. A `broadcast_unknown` may carry an empty artifact: a submission's outcome was not confirmed (the SDK's `StateTransitionResultUnconfirmed`, or a platform-wallet `…Unconfirmed` verdict that the generic mapping reads) and the write named no journal entry. There is nothing to look up; the host reads it as unknown and offers no retry. `WillBeSent`, `MaybeSent`, `Sent` or `NotSent`; `None` means the engine has no entry. Answered by E0-04 §16.6's table (§4.1). The host reads every `None` as unknown, and only `Some(NotSent)` allows a retry it offers; it calls this before it offers any retry. | `PlatformError` |

### 2.12 Platform addresses (`platform_addresses.rs`; release 0.1, lane E2)

The wallet's DIP-17 Platform payment addresses (account 0, key class 0, which every wallet the engine creates has).
The library's sync loop (`PlatformAddressSyncManager`) runs with the other Platform loops: it starts after the
bring-up when SPV starts and the network has Platform, and is quiesced when SPV stops and drained, sealed and joined
by the manager's shutdown at close. Each completed pass that changed a wallet's balances sends
`Platform{PlatformAddresses}` (§6). 0.1 had **no Platform receive address**: the wallet showed and emptied what it
found there (RELEASE-PLAN §1). 0.2 (X1b slice 1, version 55) adds the receive address and a send to a Platform address,
which ship together (§7 item 75), and (version 56) "Add from Dash wallet", a fund of the receive address from the
Core balance (§7 item 79). 1.0 (C-routes C1a-1, version 68) adds the quote of a move into Shielded (§7 item 88).
Every call refuses an unknown wallet (`wallet_not_found`) and a closed session (`network_not_open`).

`MoveToCoreOutcome`, `PlatformFundOutcome` and the corresponding pending Activity rows may report
`pending_dispatch` as `broadcast`, `queued`, or `preparing`. A broadcast needs evidence for this exact
move or asset lock. A recorded Platform move awaiting its first signature reads `preparing`, and an
unanswered signed move reads `queued`. A tracked Core lock awaiting proof with uncertain delivery
also reads `queued`. The dispatch evidence is display-only. Settlement, funding holds and repeat
send checks still use the underlying lifecycle state.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `platform_addresses()` | async | `PlatformAddressBalance`: the funded addresses (bech32m, the largest first) with their credits, the total in credits (`credits`), what one `All` move could take of it (`movable_credits`: the plan of `move_to_core_quote(All)` at the session's protocol version over these balances, so balances below the minimum input, beyond the inputs one transition takes, and the fee reserve are not movable) and that in whole duffs (`duffs`, rounded down; Home adds `duffs`, the movable part only, to the spendable total), this session's last completed pass (`synced_at`, unix seconds; `None` before one, when the balances are the ones stored at the last run), whether a pass runs now, and whether the network's protocol version as the session last knew it has address funds transitions (`sends_active`: below it a send or a top-up from these addresses is `platform.feature_off`), and `sends_off`: `Some("platform_address_sends")` where this build keeps the addresses' own funds paths off on the network (mainnet, §7 item 106), with `sends_active` then `false`; `None` elsewhere. Reads the library's memory; no network. **Implemented (release 0.1).** | `CreditsError` |
| `platform_activity()` | async | The addresses' activity, the newest first: `Incoming` (an address's balance rose) and `Outgoing` (it fell, by no move of this wallet), and `MoveToCore` rows, one per `move_to_core`, and (version 56) a `FromCore` row per `platform_fund` lock (version 95: a `Recovered` row per `recover_transfer`, kept and settled the same way, a rise up to what was left being the recover's), `Pending` until a proved apply and then `Done` with the credits added; while its apply runs the fund's address is not compared, while the fund is `Pending` and armed (armed just before an apply of its lock asks for the lock key's signature) a rise of its address up to the lock's credits is the fund's, and the first rise read after a proved apply is the fund's up to what it added less what was read so, no `Incoming` row; a fund that never signed absorbs nothing, but for a crash between its arming and the signature (§7 item 79). A `Pending` fund whose lock is known finished by its exact outpoint (the library's proved `Consumed`, live or stored, or recorded settled) is completed by the read with its estimate and `estimated: true`, as is an armed own fund Platform answered "already consumed" for; an unarmed one so answered, or whose lock the library no longer tracks once SPV caught up, closes `Failed`; never by a second lock or apply (§7 item 79). (Version 79, §7 item 100) a `FromShielded` row per `unshield_to_platform` whose dispatch hook accepted it: in the hook's accept its record is written before the spend's dispatch artifact and armed after it, before the first send (a record that cannot be written or armed refuses the send, and the hook admits a re-send only once the record is armed); only an armed record is a row; while `Pending` and armed a rise of its address up to its credits is the record's, no `Incoming` row; it is `Done` only once its artifact reads executed by the library's own proof of the spend (A5's disposition `executed`, or the release of a refused first send (#444) that published a padding nullifier; a confirmed spend the library could not attribute leaves it `Pending`), what it did not absorb then read from the first read above the baseline height it was settled done at that compares its address, the oldest record's first, and what that read did not show is no later rise's; `Failed` once its artifact reads not executed, each part it absorbed then taken over by the address's other records armed before that part was read (a pending one up to what it expects, a done one up to what it has still to read or did not see) and the rest given back once as `Incoming`. A fund's absorbed rise given back (closed, or a restored fund removed on "already consumed") goes first, by the same rule, to the address's `FromShielded` records. A record that cannot be read is a storage error; one whose activity is not the id its key names is left out. It holds no address nonce and refuses no move; `may_land` while `Pending`. The library keeps balances, not transfers: each call takes **one proved read** of the payment account's addresses and of any address a recorded move signed (nonces, balances and the proof's block height; never the sync loop's cache) and compares it with the baseline the last read stored, at its height. A read whose height is below the baseline's (a node behind) decides nothing; the first read lists each funded address once as `Incoming` for a wallet made here, and takes a restored wallet's balances as its baseline without a row. At most 200 such rows, ids and keys carrying the proof height. The read first settles the moves (§7 item 69): `Done` once the proof shows every input at or past the nonce the move signed at (with `fee_credits`, the fee the proved balances show it took; `None` when a balance before was not on record); `Failed` when it can never execute, or when a proof at a height above the first read after its call still shows every nonce below the signed one; moves sharing inputs and nonces with other terms settle as one group (`Done` on the newest with the inputs' proved debit as `credits`, `expected_duffs` and `fee_credits` `None`; the others `Replaced`; every member `unattributed`, §7 item 107). No clock ages a move out: a move nothing proves stays `Pending`, and a failed or unverified read leaves everything as stored. A record stored before its process stopped, or whose outcome write failed, is settled the same way (§7 item 69). Rule 5 applies to this read as to `move_to_core`'s, with the latch sampled after the read (§7 item 70): an unverified read decides nothing. While a move is `Pending` its inputs are not compared; once `Done`, the first fall of each input, up to what the move took from it and, on the input the fee was deducted from, the fee, is the move's and no `Outgoing` row. What came to an address the baseline does not list before a move from it is listed as `Incoming` once the move is proved done (not on a restored wallet's first read); such an address waits for an unfinished fund, at most 24 hours after the first such move, and for a read that shows the move and a finished fund (where the balances leave the fund open, 62 minutes at most in one session, and within those 24 hours). The rows, the settled moves and the new baseline are written in one durable app.sqlite transaction (the wallet's local scope, `platform_address/…` settings); a failed write records none of them. Each row carries `may_land` (a move or send that may still execute: `pending`, or `failed` by height, which the host shows as "may still go through", never as refused) and `estimated` (a `Done` send whose `credits` counts the fee estimate, §2.12 `platform_send`); identical sends of one group settle as moves do, the one that executed `Done` and the others `Replaced` (version 55). (Version 104, §7 item 114) a `RegistrationRefund` row per Shielded-funded identity create Platform executed without creating the identity, its denomination sent to the row's fallback address, listed only while it shows credits. (Version 107, §7 item 115) a cancel's `Send` row carries `cancels`, the id of the move or contact payout it cancels; absent on every other row. (#2701) a `FromShielded` row of an unshield made for an identity top-up carries `top_up` (`TopUpIntent`), the identity and what it is to gain; absent on every other row. (#3242) A close ends the read of the addresses while no move, fund or armed move out of Shielded is unsettled: nothing it read is stored and the call is `network_not_open`; it waits for any other read, and for a restored wallet's first. A wallet whose phrase the host generated (`import_generated_wallet`) is not a restored one here. On a test network, two reads in a row more than 2,000 blocks below the last one, each with a nonce free again that a done move used, are of a chain that was started over: this is a first read, and the moves done before it no longer refuse a spend for a nonce they used. Never on mainnet. A chain that has already grown to within 2,000 blocks of the last read, or past it, is not seen as started over, and a move still open from the old chain keeps holding its inputs. **Implemented (release 0.1).** | `CreditsError` |
| `incoming_transfers()` | async | Money on its way between the wallet's own balances, the oldest first: `IncomingTransfer{id, from, to, credits, duffs, since}`, `from`/`to` a `Pool` (`core`, `shielded`, `platform`). Reads only: built at each call from the engine's durable records of what this wallet started, and nothing it lists is signed, selected, held or sent by it. Routes: Platform → Core (a `ToCore` move, an exit too; `id` its `platform_activity` row id, `credits` its quoted payout), Platform → Shielded (a `ToShielded` move; `credits` what its inputs give), Shielded → Platform (an armed `FromShielded` unshield; `id` its row id), Shielded → Core (a kept withdrawal row of the wallet paying one of its own Core addresses, confirmed or with a dispatch artifact not settled unexecuted; `id` its shielded history row id). Listed from the moment the source the engine reports may have dropped (a move `done`, or still able to execute, `pending` or `failed` by height, once the cached balances `platform_addresses` reads show every input fallen by its claim; of the records signed at one set of inputs and nonces only the `done` one, else the newest; a spend from its record) until the destination the engine reports holds it (Core: an asset unlock output in the wallet's history pays the record's address the expected amount, one payout to one record, the oldest first; Platform: the record `done`, its rise read and the cached balance of its address at least what that read stored; Shielded: the move `done` and a shielded pass begun after this process first read it done completed; these two kept durably per record as a display mark, so a later move from that balance or a restart never lists them again; a withdrawal made for a payment (`purchase_moves`) is paired by its address and amount alone, whatever the device's clock said, one an older app ran, which has no link, is named by its move's record as `purchase_moves` finds it, and by a display mark once that record goes) or until it can never land. Where either side cannot be told it is listed (an overlap). Gaps remain where the engine has no proof: a deposit to an input of a move hides its drop until the move is proved `done` (so does a record without `before`), the hook's own write before an unshield's record is armed, a shield marked landed by a pass that read from a node behind; the screens' four separate reads can also differ by one read. A move of a group whose proof does not say which member executed is not listed. Core → Shielded and Core → Platform stay with `pending_shields`, `pending_platform_funds` and the unfinished transfers. An unknown wallet is `wallet_not_found`. | `CreditsError` |
| `purchase_moves(provider, order)` | async | (#2688) The moves from Shielded made for a payment (`shielded_move`'s `purchase`), the oldest first: a gift card order's, or, under one name a host gives all of a wallet's, those of payments with no order of their own (a swap's deposit, a merchant's request). `PurchaseMove{id, address, at, duffs, brings, arriving, maybe_paid}`: `id` its shielded history row's, `address` the wallet's own address it pays (one per move, so the coins there are that move's), `at` when it was recorded (UNIX seconds), `duffs` the payment it was made for, `brings` what it brings to the Dash wallet at least (its Core fee off). One withdrawal that went or still may is one entry, `arriving` until the coin list may spend its payout (an asset unlock in the wallet's history, paired as `incoming_transfers` pairs them, that is settled or the wallet's own), `maybe_paid` once a payment of `duffs` sent since that is not abandoned is in the wallet's history, or only marked as sent, which is written before it is handed to the network; a mark whose copy of the payment does not read, or marks that can't be read, count as any payment: a host never says of such a move that its payment was not sent; one never sent, or settled unexecuted, is not listed. A transition an older app ran writes no link: it is found by its move's record, through the dispatch journal's notes or its activity row. A link of this order that does not read is `storage`, unless its withdrawal never went, and so are a transition that went and that nothing names and an unreadable record of a move made for it, each for a day from when the move was recorded (one with no date that reads, for good); one of another order changes nothing. Reads only. A host moves nothing again for a payment whose move is `arriving`. An unknown wallet is `wallet_not_found`. | `CreditsError` |
| `sync_platform_addresses()` | async | Runs one pass of the library's sync for the wallet now and returns `platform_addresses()` after it; a pass already running is waited for (up to 2 minutes, then `platform.timeout`), not repeated. A session without Platform (`no_platform`) is `platform.feature_off{feature: "platform"}`. **Implemented (release 0.1).** | `CreditsError` |
| `move_to_core_quote(amount)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build), off there while no move of the wallet holds: `platform.feature_off{feature: "platform_address_sends"}` before any read; beside a held move it is quoted as below, and off once this read shows no held move unreached. What "Move to Dash wallet" takes and pays out at the network's protocol version, planned on one proved read of the payment account's addresses (rule 5 as `move_to_core`'s read): `credits` the planned debit (the withdrawal and the fee reserve: the most the move can take, #467), `fee_credits` (an **estimate**: dpp's minimum fee for the plan's inputs, `AddressCreditWithdrawalTransition::estimate_min_fee`; the fee taken may differ, and is reported by the move once done). The fee's input keeps the **reserve**, the larger of that estimate and a bound on the fee Platform meters (a withdrawal's document, threshold signing and identity-operation bound, plus per input an address entry's 1,024 stored bytes at the version's storage, load and doubled processing rates and the dearest witness check): Platform deducts the fee it meters from what that input keeps, capped by nothing else, so the debit stays within the claims and the reserve, and the grant covers it. After `All` the reserve's surplus stays on that address. `withdrawal_credits` is the withdrawal excluding the Platform fee reserve and before any Core payout fee. The quote also includes `expected_duffs` (the payout on Core: the withdrawal, converted as Platform converts one), `to` (the wallet's current receiving address: the first unused one, not marked by a quote; `move_to_core` takes it) and the `grant` (`max_credits` = `credits`, no duffs), and `exit_of` (version 84): the id of the held top-up from Platform the quote was planned beside, on its inputs only (C3-9), or (version 107, §7 item 115) of the held send it is the exit of, or (version 110) of the held cancel, or the held withdrawal or contact payout too small to cancel, it is the exit of, else `None`; the host passes it to `move_to_core`. The plan: the funded addresses at or above the minimum input, the largest first, at most the inputs one transition takes; the fee's input is the largest, which keeps the reserve. `All` takes them all less the reserve, at most Platform's largest withdrawal; `Credits{credits}` takes that many, the fee's input first, then the largest (a last input below the minimum input borrows from the one before), so a partial move never depends on what the other addresses hold. The range is the address withdrawal's own (`validate_credit_withdrawal_structure` version: the platform minimum, raised by the Core fee from the version that does so, and at least the dust floor; at most `max_withdrawal_amount`). Refuses a move while a send is `pending` and this read does not show its nonces taken, or while a cancel (`platform_cancel`) Platform has not answered holds (`credits.move_pending{id}`, as `move_to_core` would, before any passphrase is asked; version 55, version 107, version 110); beside a send or (version 110) a cancel that is not `pending` and may still execute, the move is its exit (§7 item 115), nothing movable (`platform.insufficient_credits{needed, available}`, `needed` the least withdrawal plus the one-input reserve), an amount outside the range (`credits.withdrawal_out_of_range{min, max}`), and an amount above what the inputs carry (`platform.insufficient_credits`). A read behind a nonce this wallet knows was used is read once more, within the same wait; the second one behind too is `platform.unavailable`. **Implemented (release 0.1).** | `CreditsError` |
| `move_to_core(amount, to, exit_of, grant, progress_id, purpose)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build), off there while no move of the wallet holds: `platform.feature_off{feature: "platform_address_sends"}` before any read, grant or write; beside a held move it runs as below (its exit), and is off if the read settles that hold first. With `purpose` `Payment`, `platform.sync_not_ready` before the grant is redeemed while the sync is not running (§7 item 117). Moves `amount` to `to` (the quote's address; anything but one of the wallet's BIP44 account 0 receiving addresses on this network is `invalid_argument`), at Core fee rate 1 with pooling `Never`. `exit_of` (version 84) is the quote's: the held top-up or (version 107, §7 item 115) send, or (version 110) cancel or withdrawal or contact payout too small to cancel, this move is the exit of. With it, under the move lock and after the read settled the records, the move is `credits.quote_changed` before the grant is redeemed, nothing recorded or signed, when that id names no top-up, send or cancel that still holds, nor a withdrawal or payout that holds with no cancel at this read (it landed, settled, never held, or has a cancel again), when `to` is an address a withdrawal or payout beside a named cancel pays, when its inputs no longer carry `amount` (the plan is short: `platform.insufficient_credits` becomes `credits.quote_changed` for an exit only, never an answer after signing), or when the planned inputs and nonces are not that top-up's; any other record that holds refuses it as it refuses a move. A named record must also be past `Pending`; a lost response does not rule it out. Without `exit_of`, a cancel that holds with its nonces not yet taken is `credits.move_pending{id}` (its id), as the quote refuses it, and a move beside a withdrawal or payout that has no cancel at this read is `credits.quote_changed` (version 110). A plain move checks every hold and refuses to sign beside a held send. The host passes an exit the quote's planned withdrawal (`withdrawal_credits`), never `All`, so it moves what Confirm showed or nothing. Without it the move is as below. Under the wallet's move lock it takes **one proved read** of the addresses, with rule 5: under an enforcing trust mode with the fallback latch set once the read completed (the read itself may set it), the read is repeated until its proofs used only SPV-verified quorum keys, within the money gate's wait, else `platform.context_unavailable` with nothing redeemed. The read settles and records the activity (as `platform_activity`); a move still `Pending` refuses this one (`credits.move_pending{id}`). A move `Failed` by height may still execute, so this one is planned on that move's inputs only and must sign exactly its inputs at its nonces, else `credits.move_pending{id}`. Then the quote's plan and refusals, at the nonces proved + 1 (an address Platform holds no nonce for is `platform.unavailable`); the destination; the grant or a `PlatformAddressMove` lease (`platform.grant_exceeded` below `credits`, `platform.grant_invalid` for another flow's lease), all before the grant is redeemed. Its permit is charged `credits`. Before anything is signed the move is **recorded durably** (app.sqlite, a full checkpoint) as `Pending` and able to execute, with its inputs, the nonces it signs at, each input's proved balance, the amounts, the address and the payout, and read back; a failed write or read-back is `storage` with nothing signed. Only a definitive refusal (below) clears it; a process that stops after it, or an outcome write that fails, leaves that record for the next read to settle. The payment-address keys sign (vault scope `PlatformAddress`, §7 item 67) dpp's transition, built and structure-checked at the protocol version the move was planned and pre-checked at, and the SDK broadcasts those bytes (#793): the SDK's own withdrawal call builds and checks at its live version, which a proved read can raise after the pre-check, and its refusal there comes after the signature and reads as a node's. A refusal by the check at the planned version comes before any signature, so the move fails alone. The record is `Failed` with the call's error when the transition can never execute: not every input was signed (§7 item 69). A node's error to a signed move, a structure or signature consensus error too, settles nothing (version 94): it is one node's answer, not proof, so the move keeps holding its inputs and its exact re-send stays open (#471). So that a malformed plan cannot hold forever, the SDK's own structure check (`ensure_valid_state_transition_structure`) runs before the grant is redeemed, on dpp's transition at the version the move is planned and signed at, with one placeholder witness per input (the check only counts them). Refused there with a structural consensus error, nothing is recorded, signed or held, and the move is `credits.rules_unsupported` when the proved network protocol version (the one `protocol_compatibility` reports) is above both the version planned at and the latest this build knows, else `credits.preflight_refused`, an unread version included; the consensus error and the move's kind are logged, never returned. Any other error of the check maps as the SDK's. A send and a top-up from Platform run the same check. A contact payout runs the withdrawal check with a P2PKH placeholder script before it claims the contact’s address. Otherwise the outcome is decided by the inputs' proved nonces, read once after the call, never by the call's answer alone: `MoveToCoreOutcome{state: Done, fee_credits}` (the fee taken, from the proved balances) when every input reached its signed nonce (for a group with other terms, `credits` is the proved debit and `expected_duffs` and `fee_credits` are `None`, and so is `to` unless every member named the same address (version 44); `Replaced` when another member carries it), else `Pending` (`platform_activity` settles it; the call's error, if any, is logged, not returned). **Implemented (release 0.1).** `all` is for quotes only: everything is moved as `quoted_all{credits, max_credits}`, the quote's withdrawal and grant cap; when the plan on the read before signing comes to anything else, more or less, it is `credits.quote_changed` with nothing redeemed, recorded or signed. An exit names its quoted withdrawal as `credits`. | `CreditsError` |
| `platform_receive_address()` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build): `platform.feature_off{feature: "platform_address_sends"}` there first, before any read, grant or write. `PlatformReceiveAddress{address, index}`: the payment account's lowest unused address (platform-wallet's `next_unused_receive_address`, public key material only), in the network's bech32m form (DIP-18; `dash` mainnet, `tdash` otherwise), and its index. The same address until a sync pass sees it funded (the pool's gap of 20 is the library's). No vault and no grant; no network unless the SDK's protocol version is below 11, when Platform is asked for it once first (a proven `getEpochsInfo`: the SDK can start below what the network runs until a proof raises it), as the send's quote and the send do (version 55). A session without Platform is `platform.feature_off{feature: "platform"}`, and below protocol version 11, where nothing could spend it, `platform.feature_off{feature: "platform_addresses"}`. The address is shown and put in a QR code bare: no `dash:` URI or deep link carries a Platform address (§7 item 75). Ends within 30 s (`READ_BUDGET`), else `platform.timeout`: the wait ends from outside the read, so a proof waiting for SPV cannot hold it. A proof's wait for SPV to verify its quorum ends at 10 s (`INTERACTIVE_QUORUM_WAIT`), also `platform.timeout`. **Implemented (0.2).** | `CreditsError` |
| `platform_send_quote(to, amount, retry_of)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build), off there for a new send: `platform.feature_off{feature: "platform_address_sends"}` first, before any read; the exact retry of a held send (`retry_of`) is quoted as below. What sending `amount` to the Platform address `to` takes, planned on one proved read of the payment account's addresses (rule 5 as `move_to_core`'s read). `to` is checked first, with no read: a DIP-18 P2PKH or P2SH address of this network (dw-uri's classification, the one Pay shows; dpp's own parse takes either HRP) that is not in the payment account's derived pool (platform-wallet's addresses up to its gap, and as far as the addresses it has a stored balance of; any other own address past the pool reads as another's, and nothing searches beyond it), else `credits.recipient_invalid{reason}` (`core`, `shielded`, `network`: an address of another network, `own`, `malformed`). Below protocol version 11 (address funds) it is `platform.feature_off{feature: "platform_addresses"}`. `PlatformSendQuote`: `amount_credits` (the transfer's one output), `fee_credits` (an **estimate**: dpp's `AddressFundsTransferTransition::estimate_min_fee` for the inputs and one output), `fee_source_credits` with `fee_source` (the address the fee is taken from), `fee_from_amount`, `to` (normalized), `credits` (the planned debit) with the `grant` (`max_credits` = `credits`, no duffs: the consent to that debit), `operation` (the id `platform_send` takes) and `retry_of`. **The fee.** Platform deducts the fee it meters (`DeductFromInput`) from the fee source's balance when the send executes, all of it if need be (dpp `deduct_fee_from_outputs_or_remaining_balance_of_inputs` v0: `min(fee, remaining balance)`; nothing in the transition caps it), usually about the estimate. For `Credits{credits}`, of the plans that carry the amount with the fee's input keeping at least three times the estimate (platform-wallet's band, `transfer.rs:426` at the pin, platform#3040) and at least the transfer's metered bound (`credit_costs::transfer_metered_bound`), as the band alone is below what Platform meters, the quote takes the one whose fee input keeps the least (then the fewest inputs): `fee_source` is that input and `fee_source_credits` the most the fee can take: a bound on the fee Platform meters for the transfer's inputs and output (`credit_costs::transfer_metered_bound`, #2276); `credits` = the amount plus `fee_source_credits`, the grant's cap, shown as "Total, up to". Platform takes only the fee it meters, from what the fee input keeps when the send executes (a deposit after signing included), so the debit stays within `credits` while the bound holds. It is refused only when no plan carries the amount and what the fee input keeps (`platform.insufficient_credits{needed, available}`); below the output minimum (the larger of dpp's `min_output_amount` and `min_input_amount`) or when a last input cannot borrow up to the input minimum it is `credits.send_out_of_range{min}`. `All` (Max) takes the inputs `move_to_core`'s `All` would, in full, to the output, which pays the fee (`ReduceOutput(0)`, `fee_from_amount`): the inputs give exactly their balances, `credits` = `amount_credits`, `fee_source_credits` and `fee_source` are `None` and the recipient gets the output less the metered fee, which may exceed the estimate; the output must carry the minimum and what a fee input would keep, else `platform.insufficient_credits`. Dust below the input minimum and inputs past the most one transition takes stay. **Holds.** As `platform_send` will decide, before any passphrase is asked: while a move or send may still execute (§7 item 69), a request that is not its exact retry is `credits.move_pending{id}` unless this read shows that one's nonces taken; the exact retry of a held send (the same `to`, and the same amount, or Max again) is quoted on that send's stored terms (its inputs, amounts, fee estimate and fee rule; the fee's cover is the transfer's bound) with `retry_of` its id, and a retry of a send still `pending` and not seen executed is `credits.move_pending{id}`. `retry_of` (the host's "Retry this payment") names the send this retries: the quote is then that send's exact retry whatever it became (a `to` or amount other than its own is `invalid_argument`), so a retry pressed after that send landed or was replaced is answered by its send, never paid again; with `None` a quote beside no hold is a new payment. `operation` names this quote's recipient, amount and `retry_of`; it is the session's, single-use, and only the newest 256 are kept. Its id is 128 random bits, so no id of an earlier session or process (one sent or never sent) names a quote of this one. A read behind a nonce this wallet knows was used is read once more, within the same wait; the second one behind too is `platform.unavailable`. The named retry of a send that no longer holds is quoted on any read: it is answered by its send. Its proofs wait at most 10 s for SPV to verify a quorum (`INTERACTIVE_QUORUM_WAIT`), and the whole read ends within 90 s (`READ_BUDGET` past rule 5's 60 s wait); either is `platform.timeout`, never an unproved answer. **Implemented (0.2).** | `CreditsError` |
| `platform_send_grant(operation)` | async | The grant the quoted send `operation` takes: `GrantRequest{max_duffs: 0, max_credits}` with its quote's `credits`. For dw-app's `authorize_platform_send`, which issues that `platformOp` grant and then binds it with `platform_send_bind`. Another wallet's, an unknown or a sent operation is `invalid_argument`. No network, no vault. **Implemented (0.2, version 55).** | `CreditsError` |
| `platform_send_bind(operation, grant)` | async | Makes `grant` (the one `authorize_platform_send` just issued for `operation`) the grant that pays the quoted send `operation`; a later bind replaces it and returns the grant it replaced (`None` on the first), which dw-app revokes. Not a host call: dw-app binds only a grant it issued for that operation, and revokes that grant when the bind fails. Binding narrows what pays the send, not what the grant pays: it stays an ordinary `platformOp` grant of that cap, as `authorize` issues, until it is redeemed, revoked or expires. Another wallet's, an unknown or a sent operation is `invalid_argument`. **Implemented (0.2, version 55).** | `CreditsError` |
| `platform_send(operation, grant, tip, payee, accept_earlier)` | async | With `payee` (`KnownPayee`: whom the address belongs to) refused as `check_payee` refuses, before anything is signed; not a retry, which is the held send itself. The optional `TipBinding` persists with the payment. Before signing, including on retries from history, prove the original identity, optional username and published address again or refuse with `credits.tip_changed`. Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build), off there unless the operation is a held send's retry: `platform.feature_off{feature: "platform_address_sends"}` before the operation is taken, any read, grant or write. Sends the quoted `operation` (another wallet's, an unknown or a used one is `invalid_argument`: quote again) as `move_to_core` moves (its lock, read, settlement, plan on a held move's inputs, nonces, record before signing, outcome by proved nonces), with its `to` and the protocol version checked again as by `platform_send_quote`, and dpp's address funds transfer (one output, built, checked and signed at the version planned at, as `move_to_core`'s, #793) in place of the withdrawal. The record carries `kind` `transfer` and the protocol version it was signed at; its activity row is a `Send` with `to` the recipient and no payout. **Authority.** A send pays someone else, so it takes only the grant issued for its operation (`platform_send_grant`, then `platform_send_bind`, as dw-app's `authorize_platform_send` does), redeemed into a lease of flow `PlatformAddressSend` for this send alone. Any other grant (one issued for another operation, or for none) and any lease id is `platform.grant_invalid` before anything is redeemed: the grant stays unused and the operation quoted (a lease another action holds never pays a stranger). The grant must cover `credits` (`platform.grant_exceeded`). **The fee as reviewed.** The operation keeps the plan its quote showed. A new send is planned again on the read under the lock, and is `credits.quote_changed` before anything is redeemed when that plan takes the fee from another `fee_source` than the quote named, or another amount from it; other inputs may differ, since the grant still caps the debit and Confirm names only the fee source. A held send's exact retry signs its stored strategy, as before. The operation fixes what is paid; its grant consents to it, once. **Holds.** A send and a move share the wallet's one hold. Under the lock, after the read settled the records: an operation with no `retry_of` (a new send) is `credits.move_pending{id}` while any move or send is `pending` or may still execute (a hold that appeared after its quote included). An operation with `retry_of` answers that send: `Done` (it landed, before or after the quote) returns its outcome and signs nothing; `pending` is `credits.move_pending{id}`; `failed` and still able to execute is re-signed on its stored inputs, nonces, amounts, fee estimate and fee rule, whatever the balances are now (they only rise until its nonces are taken); `replaced` or `failed` for good returns the outcome of the identical send that landed in its place, if any, else its own. So a retry never becomes a new send, and of a group at most one executes. A move beside a held send waits until it settles, unless it is that send's exit: a `move_to_core` naming it in `exit_of`, at its exact inputs and nonces (version 107, §7 item 115). A new send whose inputs could not fund their own `All` move to Core at the version it signs at is `platform.insufficient_credits{needed, available}` at the quote and again before the grant is redeemed (version 107), so every held send has an exit; an exact retry is not checked. **Release.** Only evidence releases a held send: its nonces proved taken, by it or by the identical send in its place. A node's error to its retry, a consensus error too, releases nothing (#471). `PlatformSendOutcome{id, credits, amount_credits, fee_from_amount, to, state, may_land, fee_credits, estimated}`: `credits` is the amount until it is `Done` and then what it took as the balances show it (an "about" figure: a deposit to the fee source while the send settled hides that much of the fee, so the gross debit can be larger): its inputs plus the fee taken from the fee's input, the figure `fee_credits` the fee source's fall shows or, when the balances do not show it (a deposit to that input in between; `fee_credits` `None`, `estimated`), the estimate (a deposit to the fee input smaller than the fee, between the send and the read that settles it, makes the proved figure read low: nothing on the balances tells them apart); for Max, whose output paid the fee, its inputs alone (`fee_credits` `None`). `may_land`: it may still execute, once (`pending`, or `failed` by height). Its `Send` row carries the same `credits`, `may_land` and `estimated`. **Implemented (0.2).** A new send of everything whose plan on the read before signing comes to another amount, cap or fee than its quote is `credits.quote_changed`, the grant kept; an exact retry keeps its stored terms. | `CreditsError` |
| `platform_cancel_quote(of)` | async | (Version 107, §7 item 115.) What cancelling the held move to Core or contact payout `of` takes: its inputs, at its nonces and at the credits each gave it, transferred to one of the wallet's own Platform addresses, the fee from the one output (`ReduceOutput(0)`). One proved read (rule 5 as `move_to_core`'s). `of` must name a `ToCore` or `ToContact` record that holds and whose nonces the read does not show taken, else `credits.quote_changed`; while any record is `pending` it is `credits.move_pending{id}` (that record); any other record that holds and is not a withdrawal at `of`'s inputs and nonces (a send, a top-up, a cancel of other terms, or a hold at other inputs) is `credits.move_pending{id}`. A conflicting stored link at that key refuses a new cancel, including one of the conflicting record. Off on mainnet (the flag's refusal, §7 item 106, before any read) unless a cancel of `of` still holds: no new cancel is offered there, and the held record waits for its document. `PlatformCancelQuote{of, credits, fee_credits, to, grant}`: `credits` the held record's amount (the inputs' sum, what the cancel may take), `fee_credits` the transfer's fee estimate for those inputs and one output, `to` the payment account's next receive address (never an input), and the `grant`; while a cancel of `of` still holds, the quote is that cancel's exact re-send, with its `to` and `fee_credits` as signed, whatever the fee or the receive address is now, (`max_credits` = `credits`, no duffs). Below the transfer's minimum plus its fee it is `credits.send_out_of_range{min}`. **Implemented (version 107).** | `CreditsError` |
| `platform_cancel(of, to, grant)` | async | (Version 107, §7 item 115.) First, before the lock, any read or grant: `platform.unavailable` in a session without Platform, else `platform.restored` while the restore holds the wallet's Platform funds (as for `move_to_core` and `platform_send`; both under the error codes), ahead of the mainnet flag's refusal; the held record stays held and is offered again once that clears. The quote's cancel of `of` to `to`, run as `move_to_core` runs a move (its lock, read, settlement, nonces, durable record before signing, outcome by proved nonces), with the library's `transfer` (`ExplicitWithNonces`, one output, fee from the output) in place of `withdraw`. Off on mainnet unless a cancel of `of` still holds, as for `platform_cancel_quote`, but checked under the lock after the read and its settlement: a new cancel there is the flag's refusal before anything is planned, granted, recorded or signed. `to` must be a Platform address of this network in the payment account's pool and no input of the cancel, else `invalid_argument`. Under the lock, `of` is checked again as by `platform_cancel_quote` (`credits.quote_changed` when it no longer holds; every other hold checked as for an exit; a cancel of `of` that still holds is `credits.move_pending{id}` unless this one pays its `to`, and then it is that cancel's exact re-send, planned on its terms (its fee as signed), so one cancel's terms hold at a time; of two such cancels, whichever executes settles the other as `Replaced` beside a move, `Failed` beside a payout), and the plan must sign exactly `of`'s inputs at its nonces, each giving what it gave `of` (`credits.quote_changed` when the inputs no longer carry it). Authority: the quote's grant or a `PlatformAddressMove` lease (it pays only the wallet), never a `PlatformAddressSend` one (`platform.grant_invalid`); `platform.grant_exceeded` below `credits`. The record is a `transfer` with `cancel_of` = `of` (`#[serde(default)]`), stored with `kind` `to_contact` (§7 item 115); its activity row is a `Send` with `cancels` = `of` and `to` the own address. Of `of` and its cancel only one executes, and `of`'s withdrawal document says which: present, `of` is `Done` and the cancel `Failed`; read absent at or above the height the nonces were proved taken, the cancel is `Done` and `of` `Failed`; unread, behind or unverified, both hold. Neither is ever `Replaced`. A node's error to it settles nothing. `PlatformSendOutcome` as `platform_send`'s. If an equivalent cancel carries the settled result, its row supplies the outcome. **Implemented (version 107).** | `CreditsError` |
| `platform_fund_quote(amount)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build): `platform.feature_off{feature: "platform_address_sends"}` there first, before any read, grant or write; on mainnet otherwise as on every network since its funds review (§7 item 106). What adding `amount` (`FundAmount`: `Duffs{duffs}`, or `All`, a Core Max, below) of the Core balance to the wallet's Platform address takes ("Add from Dash wallet"). The protocol version is refreshed first; below 11 it is `platform.feature_off{feature: "platform_addresses"}`. `PlatformFundQuote{duffs, fee_duffs, total_duffs, fee_credits, credits, to, grant}`: `fee_duffs` the asset lock's Core fee bound, `total_duffs` = `duffs` + `fee_duffs`, `fee_credits` Platform's fee **estimate** (dpp's `calculate_address_funding_from_asset_lock_min_required_fee` for no input and one output; it comes out of the lock's credits), `credits` = `duffs` × 1000 − `fee_credits` (about what the address gains), `to` the receive address `platform_receive_address` names (bech32m) and the `grant` (`max_duffs` = `total_duffs`, no credits). Refused below the fee estimate plus one duff (`credits.below_minimum{min}`), while a fund lock of this install is open and not of unknown consumption (`credits.fund_pending{txid}`), above the spendable balance (`credits.funding_insufficient{needed, available, held, held_reason}`), under the registration funding policy (`credits.coins_locked`) and when the fewest coins that cover `total_duffs` are more than 50 (`credits.too_many_inputs{inputs, max}`: the lock's InstantSend proof would not fit the transition). An earlier unresolved Platform funding of the wallet returns `platform.broadcast_unknown{artifact}` or `platform.will_be_sent{artifact}` for a typed quote that would pass or report a shortfall or locked coins, and for a Core Max that would report locked coins or fall below the minimum. `max` is `None`. **Core Max (`All`, version 72, §7 item 92):** the quote of one lock of every final coin (confirmed or InstantSend-locked) of BIP44 account 0, the fee out of the lock: `total_duffs` the coins' sum (the grant's `max_duffs`), `fee_duffs` the lock's fee bound, `duffs` = `total_duffs` − `fee_duffs` (the lock's value, at least), `credits` = `duffs` × 1000 − `fee_credits`, and `max` = `CoreMax{inputs, left_duffs, arriving_duffs, coin_set}`: the coins it spends, the spendable coins of the wallet's other accounts (BIP32, DashPay receiving, CoinJoin), which stay, and the account's coins not final yet (or immature coinbase outputs), which stay. It holds the wallet's CoinJoin claim for the read: `credits.mixing_active` while the wallet mixes, `credits.move_running` while a sweep, consolidation, drain or send again of its chunks runs. A locked or held coin stays, by the rule of a typed amount (the funding policy under registration costs): `CoreMax`'s `held_duffs` is their sum and `held_reason` the first reason; one that dust protection locked is in neither. Refused, all before signing: a coin that rule refuses `credits.coins_locked`; a denomination Dash Core counts as mixed, a coin the wallet cannot place on a funding address, or a held coin of a history read in part, `credits.coins_locked` with its reason; more than 50 coins `credits.too_many_inputs{inputs, max}`; a lock below the fee estimate plus one duff, or no coin, `credits.below_minimum{min, max}` with `max` = `CoreMaxShort{duffs, left_duffs, arriving_duffs, arriving_clears, arriving_block, other_arriving_duffs}`: what the lock would be (`total_duffs` − `fee_duffs`, the figure held against the floor), `CoreMax`'s `left_duffs` and `arriving_duffs`, and whether the same plan of the final and arriving coins together, every arriving coin taken as final, would clear the floor (no coin held, at most 50, the sum less their fee bound at least the floor; false with nothing arriving) (any other below-minimum has `max` `None`, version 93, §7 item 108; `arriving_duffs` and `arriving_clears` version 99, item 110); `credits.fund_pending{txid}` as above. No vault. `coin_set` identifies the sorted final outpoints. If the combined plan would fail even after confirmation, `arriving_block` distinguishes a held input from the input cap. `other_arriving_duffs` counts arriving coins in accounts Max cannot spend. **Implemented (0.2; `All` 1.0).** | `CreditsError` |
| `platform_fund(amount, grant, progress_id)` | async | Where the build keeps `platform_address_sends` off on mainnet (§7 item 106; on in this build): `platform.feature_off{feature: "platform_address_sends"}` there first, before the hold, the fund lock, any read, grant or write; the resume of a lock already out is not. On mainnet otherwise as on every network since its funds review (§7 item 106). "Add from Dash wallet", a shield's two steps (§2.13 `shield_from_core`) with another lock type and target. Until Core and the vault can fund it is refused as a top-up is (`platform.signer_unavailable` for a locked vault, `platform.unavailable` while SPV or the bring-up starts, else `platform.context_unavailable`). Under the wallet's fund lock: the quote's checks, the dispatch journal's next free step `paddr/<k>/funding` (a step `MaybeSent` is `platform.broadcast_unknown{artifact}`, `WillBeSent` `platform.will_be_sent`), the grant's funding cap (`platform.grant_exceeded`) and a `PlatformAddressFund` lease (another flow's is `platform.grant_invalid`). **The lock:** an asset lock of `duffs` (funding type `AssetLockAddressTopUp`, credit key `m/9'/coin'/5'/4'/0`, vault scope `PlatformFunding`, §7 item 79), its Core inputs signed by the lease's counted funding signer, at most 50. Whether a lock is out is decided by the step's own signed-lock record, never by the call's result: with none, the call's refusal is returned (`credits.coins_locked`, `credits.too_many_inputs`, …) or, when the broadcast cannot be ruled out, `platform.broadcast_unknown{artifact: step}`. A lock out is recorded in the activity (`FromCore`, below) and, without its InstantSend or ChainLock proof yet, answered `ProofWaiting`. **The apply:** platform-wallet's `fund_from_asset_lock` of that proved lock (`FromExistingAssetLock`, never a new lock) with no address input and the receive address as the one remainder output, which pays Platform's fee, signed with the lock's credit key only (the lease's uncounted funding signer, narrowed to the key the lock's credit output pays) under a call permit. It runs through the unfinished-transfer runner (§2.14) with the type-4 kind, the one apply path of `platform_fund`, `resume_platform_fund` and the recovery's finish, under the wallet's fund lock; only Platform's "already consumed" naming the applied outpoint is the unproved answer, any other failure after the signature reads as one of unknown consumption. Platform executes at most one apply of an outpoint (`verify_is_not_spent`; §7 item 79). `PlatformFundOutcome{txid, state}`: `Applied{credits}` (proved; the lock is settled in the journal and `credits` is the address's proved gain, at most the lock's credits, else the estimate), `ConsumptionUnknown` (a failure after the transition was signed: the lock stays pending, "Checking", until a proved apply; or Platform's unproved "already consumed" for the outpoint: the lock is taken as finished elsewhere and leaves the pending list, its activity ending as §7 item 79 says; neither blocks a new fund), `NotApplied{error}` (refused before the transition was signed; nothing reached Platform; the lock stays pending) or `ProofWaiting`. **Core Max (`QuotedAll{coin_set}`, version 113, §7 item 92):** under the fund lock it takes the wallet's CoinJoin claim (`credits.mixing_active`, `credits.move_running`) and holds it through the funding, so no mixing starts meanwhile; reads the plan again under the coin fence (the quote's refusals), which its call permit then keeps; the grant's funding cap must cover the coins' sum (`platform.grant_exceeded`, the grant unused). The lock is a `DrainAll{minimum_lock_duffs}` build of `Bip44{0}` (the fee estimate plus one duff), of the same type, step and credit key, signed by a drain signer of the call (as `shield_mixed_coins`'s, §2.13): it signs only the planned coins, one signature each, their sum within the grant, and admits the build before its first signature only when its inputs are exactly the planned coins at their planned values, each confirmed or InstantSend-locked, and its one output is the lock's burn of a credit to the next address top-up key within the planned fee of the planned sum. Any other build is refused unsigned, nothing tracked, recorded or sent and the Funding charge refunded: `credits.coins_changed` (quote again), or `credits.below_minimum{min}` for a credit below the minimum. The lock then pends, applies and resumes as any fund's (`pending_platform_funds`, `resume_platform_fund`, never a new lock). `QuotedAll` supplies the displayed quote's `coin_set`. A different set of final outpoints or an execute call with the quote-only `All` returns `*.coins_changed` before the lease, with the grant unused. **Implemented (0.2; `All` 1.0).** | `CreditsError` |
| `pending_platform_funds()` | async | `PendingPlatformFund{txid, duffs, proved, consumption_unknown, state}` for each open asset lock of type `AssetLockAddressTopUp` that a `paddr/` step of **this install** signed and no proved apply settled, by txid. `state` is the lock's §2.14 `UnfinishedState`: a `tooSmall` or `unsupported` one can't be finished in this version (no Finish), and neither it nor a `checking` one blocks a new fund; any other open one is `credits.fund_pending{txid}` for the next. A lock no such step signed (a restore on a new install, another app on the seed) is not listed and blocks nothing (a wallet removed and imported again keeps its steps, so its locks stay listed here): `unfinished_transfers` lists it and `finish_transfer(platformAddress, …)` and Finish transfers finish it (§2.14). **Implemented (0.2).** | `CreditsError` |
| `resume_platform_fund(txid, grant, progress_id)` | async | "Pending — finish" / "Check again": applies the pending fund lock `txid` (one `pending_platform_funds` lists; else `invalid_argument`) again, whatever its consumption, as `platform_fund` applies it: the same outpoint, never a new lock, to the address its activity record names (else the receive address), under a `PlatformAddressFund` lease of `grant`. A lock with no proof waits up to 30 s for one, else `ProofWaiting`. Only a proved apply settles it. Gated and serialized as `platform_fund`. **Implemented (0.2).** | `CreditsError` |
| `platform_shield_quote(amount)` | async | Gated by Platform's protocol version only, on every network mainnet included: address funds (11, `platform.feature_off{feature: "platform_addresses"}`) and the shielded pool (12, `shielded.not_active`). What moving `amount` (`WithdrawAmount`) of the payment account's credits into the wallet's own shielded account 0 takes (C-routes D-C1, C1-4; the move itself is C1a-2). The pool's gates come first, as §2.13 orders them: while `spends_available` is false `platform.unavailable` before any read (version 103, §7 item 111), then one proved read of the protocol version, below 12 `shielded.not_active`, then the account's viewing keys bound, else `shielded.not_synced{account}` (address funds, 11, are implied). Then one proved read of the addresses with rule 5 as `move_to_core`'s (`platform.context_unavailable`), and the hold: any move or send that may still execute (`Pending`, or `Failed` by height, its nonces not yet taken) is `credits.move_pending{id}`, since a shield signs no other record's terms. The plan is the input-0 planner's: platform-wallet's `shield_to` takes the fee from input 0 (`DeductFromInput(0)`), the first input in `PlatformAddress` order, so input 0 is the first funded address whose balance is above the reserve (`shield_fee_reserve_credits` at the version, twice the flat shielded fee) and keeps the reserve unclaimed; funded addresses before it are left out, later ones below `min_input_amount` too, and at most `max_address_inputs` are taken. An amount is claimed from input 0 first, then in address order; a later input's last share below the input minimum borrows from the input before it, so the claims (less the pool fee on input 0) total the amount exactly. `All` (Max) is the usable balance less the reserve. `PlatformShieldQuote{credits, pool_fee_credits, fee_reserve_credits, debit_credits, inputs, grant}`: `credits` the note's value; `pool_fee_credits` the flat fee (`compute_minimum_shielded_fee` of the two-action bundle) that `shield_to` adds to input 0's claim; `fee_reserve_credits` what input 0 keeps, from which Platform takes the fee it meters at execution, with no cap ("about"); `debit_credits = credits + pool_fee_credits + fee_reserve_credits`, the planned debit; `inputs` each address (bech32m) with its claim as the transition sends it, input 0 first with the pool fee; `grant` `{max_duffs: 0, max_credits: debit_credits}`. No claim exceeds its address's proved balance. More than the usable balance less the reserve, or nothing above the reserve, is `platform.insufficient_credits{needed: amount + reserve, available}` (`available` the usable addresses' balance, or, when none is usable, the largest funded address's, since input 0 is one address, so `needed > available` always); an amount of 0 is `credits.send_out_of_range{min: 1}`. Reads only: nothing is recorded, redeemed or signed. **Implemented (1.0 C1a-1).** | `CreditsError` |
| `platform_shield(amount, grant, progress_id)` | async | The move `platform_shield_quote` quoted, in one Shield transition from the payment account's addresses into the wallet's own shielded account 0, with no Core hop and no asset lock. The quote's gates first, then the account's own payment address (`shielded.not_synced{account}` while unbound). Under the move lock it is planned on one proved read with rule 5, beside no hold (`credits.move_pending{id}`), as the quote plans it. dpp builds the bundle at that version with placeholder witnesses and Platform's structure check refuses it before anything is redeemed, recorded or signed (`credits.preflight_refused`, `credits.rules_unsupported`). Then the grant (`platform.grant_exceeded`, `platform.grant_invalid`, a lease other than `PlatformAddressMove`), and a `to_shielded` move record, `pending`, with each input at its proved nonce + 1 and its share, written and read back before the restricted signer signs that same bundle at those nonces, input 0 also claiming the pool fee, `DeductFromInput(0)`. It settles as every move does, by its inputs' proved nonces, never by Platform's answer: `PlatformShieldOutcome{id, credits, fee_credits, state, may_land}`, `credits` the note's value. An unknown outcome stays `pending` and holds the next move, send, shield and top-up; one `failed` by height holds until its exit, a "Move to Dash wallet" at its key, or its nonces taken. A restart settles it the same way. Its activity row is `to_shielded`. Everything as in `move_to_core`: `quoted_all`, else `credits.quote_changed`. | `CreditsError` |

**1.0 C3a ruling (version 75).** A 0.2 or earlier build reading a 1.0 store cannot parse a record of `kind`
`to_identity`, skips it and so drops its hold. It pays only the user's own identity, and Drive takes each nonce once,
so nothing is paid twice; the record settles when 1.0 reads it again.

**0.1 rulings.** The move pays only the wallet's own Core address, so a move that lands after it was marked `Failed`
moves the user's credits to the user's wallet; even so a move that may still execute holds its inputs' nonces, so
two moves never both spend them (§7 item 69). A nonce another device's spend took reads as the move done (0.1 has
one device per wallet). No Max drain of the shielded pool.

**0.2 rulings (version 55, the slice).** A send pays someone else, so a send that lands after it was marked `Failed` pays that
recipient: the hold makes sure at most one of a group executes and that a retry can only be the same send, and the
host says "may still go through" for `Pending` and `Failed`. The one-device assumption stands: with a second device
spending the same addresses, a nonce it took reads as our send done. A 0.1 build reading a 0.2 store cannot parse
a record of `kind` `transfer`, skips it and so drops its hold; moves only pay the wallet's own Core address, so this
pays no one twice, and a send the downgrade skipped settles when 0.2 reads it again.

**0.2 rulings (version 55, review round 2).** The quote names one operation, and the send pays only it: a retry is
the quote of a held send's exact retry, decided again under the lock, so a send that landed between the quote and
Confirm pays nothing more. What the fee's input keeps at the quote is a snapshot, not a ceiling (the review round 3
ruling below); the choice of that input makes it as small as the band allows; no smaller cap exists at the pin without a second output (a change
output reduced by `ReduceOutput` would cap it, at a second output's fee and minimum; not done). The bound holds at
the quote: a deposit to the fee input afterwards raises what it keeps, and a send whose bound then exceeds its grant
is `platform.grant_exceeded` before anything is signed. "Move to Dash wallet" deducts the same way: Platform
meters its fee and takes it from its fee input at execution, up to what that input then holds; the quote shows the
estimate. The release of a held send compares its inputs, nonces, terms and protocol
version: at one protocol version those fix the transition (dpp's serialization is the version's, the signatures are
deterministic), so another build's refusal of the identical transition is this one's. Superseded at version 94 (#471): no refusal releases a held send, only proof that its nonces are taken (`platform_send`).

**0.2 rulings (version 55, review round 3).** The fee is Platform's to meter and take from the fee source at execution, so what the quote shows is no maximum: `fee_source_credits` is what that address keeps at the quote, and a deposit to it after signing can pay a larger fee, also for a held send that lands late. The grant's cap is the user's consent to the planned debit, the amount plus that remainder; it does not bound what a signed transition may take later. The host shows the estimate and the source ("usually about X; Platform takes the actual fee from <address>"), and the outcome's debit as "about". A hard cap would need a construction whose signed amounts enforce it: one extra output of the wallet's own, with the fee taken from it by `ReduceOutput` (a second output's fee and minimum; not done). Operation ids are random and per session, and a send's grant is issued for its operation, so neither a stale id nor another quote's grant pays it. The release of a held send compares the protocol version it was signed at; Platform validates at the version it runs, so a later version that relaxed a stateless rule could accept a released payload. A send from other addresses would then not meet it at the nonces. No such relaxation is known; the risk is noted. Superseded at version 94 (#471): no refusal releases a held send, only proof that its nonces are taken (`platform_send`).
### 2.13 Shielded funds (`shielded.rs`; 0.1 E1, RELEASE-PLAN §1 "Shielded")

The wallet's Orchard account 0 in Platform's shielded pool, over platform-wallet's `wallet::shielded` at the pin: the
coordinator's sync and balance, `fund_from_asset_lock.rs` (Core → Shielded), and the wallet's
`shielded_transfer_to_with_keyset` (Shielded → Shielded) and `shielded_withdraw_to_with_keyset` (Shielded → Core),
which take the key set the lease released, never the seed. Keys are platform-wallet's own ZIP-32 derivation, `OrchardKeySet::from_seed`
(seed, network, account 0): the spending key at `m_orchard/32'/coin'/0'` (coin 5 on mainnet, 1 elsewhere), as iOS
derives it through the FFI. The viewing keys are bound to the library at the session's Platform start, or by the first
shielded call that finds the account unbound, and persisted through the session's store (`shielded.sqlite` holds the
network's note tree), so a restart rebinds without the seed; the spend authority is derived in the vault for one spend
and dropped when it returns (§7 item 72).

For tips (§2.7), the SDK assigns a separate Orchard account at `0x40000000 + identity_index`.
Before collection, the engine checks the identity’s master key against the vault and verifies both bound addresses.
Only the shielded transfer uses the selected account’s spending key. Withdrawals, unshielding and identity
creation still use account 0. Dispatch records from before schema 13 default to account 0.

The move from the Platform addresses into this account is §2.12's (`platform_shield_quote`, 1.0 C1a-1): its money,
hold and plan are the addresses', and it refuses with this section's gate codes through `CreditsError::Shielded`.

`ShieldOutcome` reports the same dispatch evidence for a Core lock waiting for its proof. The
desktop facade reports `queued` for an unconfirmed Shielded spend and its corresponding Activity
row, including a withdrawal to a Platform address. The pinned library's unconfirmed result can
mean either an acknowledged broadcast or an unresolved delivery, and its pending Activity row
is written before broadcast. A proved result still settles the move as before.

**The gate.** Every call except `shielded_status` first reads the network's protocol version (the SDK's proved version,
refreshed by one proved read while it is below the activation) and refuses below `SHIELDED_ACTIVATION_VERSION` (12, the
pin's `SHIELDED_POOL_INITIAL_PROTOCOL_VERSION`) with `shielded.not_active{protocol_version, activation_version}`; the
UI shows "Shielded is not active on this network yet". `shielded_status` reports it as `active: false`. The engine reads
it through the shared helper (`NetworkSession::protocol_version`, then `refresh_protocol_version` only below the
activation: the SDK's version only rises, and its floor is 13 on mainnet and testnet at the pin).

**Amounts.** What leaves Core is in duffs; what the pool holds and spends is in credits (1 duff = 1000 credits). A spend
quotes its fee and asks for `PlatformOp{max_credits}` = credits + fee; a shield asks for `PlatformOp{max_duffs}` = the
lock plus its fee bound, like a top-up.

**Leases.** `shield_from_core` and `resume_shield` run under a `Shield` lease, the spends under a `ShieldedSpend` lease
(§7 item 72), each begun from the call's `grant` or named by a lease id of that flow (a payment to somebody else takes the grant issued for it, no lease); any other flow's lease is
`platform.grant_invalid`.

**Sync and events.** The library's own shielded sync loop never runs. While the session's Platform side runs, its
supervisor starts one guarded pass (below, "Unconfirmed spends") with the other loops and one every interval after
(the library's `ShieldedSyncManager` interval, 60 s, and its cooldown: a pass within 30 s of one that found nothing is
skipped). A close (a quit, or a network close once it goes ahead) ends the library's scan of a pass that can settle no
payment and starts no other: nothing the cut scan read is published, a call that asked for the pass reads it as not
finished, and the next session scans again, as every session does. A pass that can settle one (a payment of unknown
result or not settled yet, or one that can't be read) is waited for. A lock and a wallet's close wait for every pass.
A pass that changes the account, a spend, and an applied shield signal `Platform{change: shielded}` (§6); hosts re-query
`shielded_status` and `shielded_history`.

**Transfer progress.** `shield_from_core`, `shielded_send`, `unshield_to_core`, `unshield_to_platform`, `platform_fund`,
`resume_platform_fund` and `move_to_core` accept
an optional host-chosen `progress_id` (a u32 correlation ID). With an ID, the engine emits
`MoveProgress{network, wallet_id, progress_id, stage, status, can_cancel}` when it begins checking the transfer and
when it starts the next stage. The stages (`MoveStage`, in the order a move may report them; a move
reports only the stages its route takes, and never an earlier stage after a later one) are
`CheckTransfer`, `CoreAssetLock`, `ConfirmCoreLock`, `ShieldedProof`, `BuildPlatformWithdrawal`,
`PlatformSubmission`, `ConfirmPlatformWithdrawal`, `CreditPlatform` and `RefreshShielded`. The status
(`MoveProgressStatus`) is `Running` when a stage starts; a move's last event reports its outcome at the
stage it reached: `Done`, `Pending` (not settled yet: an unknown broadcast, or a balance refresh that
could not complete) or `Failed{code}` with the refusing error's code. `can_cancel` says whether
`cancel_move_check` may still end the move: when its grant is about to be redeemed the event of its stage comes once
more with `false`. An event belongs to the move whose
`network`, `wallet_id` and `progress_id` it carries. A Platform fund builds and broadcasts the Core asset lock and waits for
its proof in the same stage. A resume checks the existing lock and waits for its proof when necessary.
Both report Platform submission when preparing to apply the proved lock, then the balance update on a
proved apply. A withdrawal to Core builds the Platform transition, submits it for confirmation and
verifies the withdrawal with a proved read. Its completion does not wait for the Core payout to arrive.

A shield funds a Core asset lock and obtains its proof, then builds the
Shielded proof. The unshields and a Shielded send begin with the Shielded spend proof. Signing the shield transition or
entering the spend dispatch hook begins the Platform submission stage. A proved Platform result begins
the Shielded balance refresh. The refresh reports `Done` only when this pass scanned this wallet and the
post-scan balance was available. Otherwise the refresh reports `Pending`, preserving the confirmed
move outcome and withholding the balance line. An unknown broadcast also reports `Pending` and retains
the command's recovery information. A definitive error reports `Failed{code}` at the failing stage. A confirmed Shielded
withdrawal still reaches the Dash wallet when its Core asset unlock is mined. These signals do not
affect signing, holds or settlement.

The Orchard prover's key is built in the background when the Platform side
starts on an active network (about 3.5 s of CPU, `docs/research/shielded-cost.md`); a spend that comes first builds it
inline.

**Unconfirmed spends (E0-04 Q15, ruling (c) for 0.1).** A send or an unshield whose broadcast the library could not
confirm returns `ShieldedSpendOutcome{state: pending, unresolved}`, never an error and never failed. The library keeps
its notes reserved, its history row pending (for the session: the shielded store keeps activity in memory,
`file_store.rs:749-769`, so after a restart the row returns only when the scan re-derives it) and its signed transition, which the sync pass re-sends byte for byte, at
most 3 times. The scan resolves it: the row turns `confirmed` when the notes are seen spent (done). The prune backstop ends
it otherwise: `failed` (not executed, the notes released) only when the notes it takes are all known unspent, and
else unresolved, with the notes still held until that is acknowledged, which is no proof that it did not execute.
With the dispatch hook set (below) a rejection alone settles nothing: one node's answer to a re-send cannot show that
an earlier send never executed, so the library counts the attempt and keeps the record and its reservations
(platform-wallet's `DefinitiveRejection` becomes inconclusive), and the scan or the prune decides. `unresolved` (and `shielded_status.unresolved_spends` until then) names
the row (`activity_id`), Platform's hash of the transition (`transition`, SHA-256 of its bytes) and the re-sends so far.
The facade has no resend, and a host must not offer a retry or a new send of the same payment for a pending one. The
re-sends run only inside the session, in the engine's own sync passes (the library's loop never runs): a pass is
admitted only while the session is open, the dispatch hook is set (below) and each wallet holding a spend stored before
any hook was set holds its background lease, with every such spend recorded first in the dispatch journal (schema 9);
a spend stored under the hook is on record by its artifact, written before its first broadcast. A spend holds the passes
off from its library call until its call's outcome is read. Inside the pass the library asks the
hook before each re-send of a spend stored under it (below). A lock (async, synchronous or the relock timer's) and the close
wait for a pass in flight to end, so no re-send runs after a lock completes or a close returns; the close then seals
the coordinator. A lock completes at its `LockProgress::Done`; the async `lock_vault` also returns only then, while
the synchronous `lock_vault_sync` (dw-ffi's `Vault.lock`, the console's `walletlock`, the relock timer) returns once
its own vault gate ran, before the drain, so a pass admitted earlier may still re-send until `Done`. A re-send signs nothing: the bytes are those the spend's lease charged.

**The dispatch hook (version 65).** The engine sets platform-wallet's `ShieldedDispatch` hook on the network's
coordinator every time it opens `shielded.sqlite` (the Platform start, or the session's first shielded call), before
the coordinator is used: the library keeps no hook across an open. With it, the library stores a spend's signed
transition, unsent, before anything is broadcast, then asks the engine, and sends only on its `Ok`:
- **Before the first broadcast** the engine accepts a spend only while the session is open, when each note the spend
  selected is a note of the account (the nullifier of a padding action is not one) and they are exactly the notes the
  library reserved for it, and only after the spend's artifact is written to `dispatch.sqlite` (schema 11,
  `synchronous=FULL`): the wallet, the history row, Platform's hash of the transition, its kind, its anchor, the
  nullifiers of the notes it takes and of every action it publishes. Before the engine writes anything of the spend
  (the library's unsent stored spend already exists), one proved read of Platform's anchors tree must find the
  spend's anchor recorded; a read that fails, or does not find it, refuses the spend and the engine writes nothing.
  When a read that finds it is SPV-verified (whatever the trusted-only toggle says), its height is kept in
  `app.sqlite` (by wallet and Platform's hash of the transition, the highest kept, committed under `synchronous=FULL`
  so a power loss does not lose it) as the height the anchor was proved recorded at, which "Refused first sends"
  below orders by; a height that cannot be kept refuses the spend, and an unverified read lets the spend go without
  keeping a height. Anything else is refused and nothing is sent.
- **Before a pass re-sends** a spend stored under the hook, the engine allows it only when the journal holds that
  artifact (same wallet, history row and hash, written by the engine before the first broadcast, neither settled nor
  archived), the wallet holds its background lease and the session is open. A spend imported from a 0.1 journal, one
  the journal does not hold and one it cannot read are refused; the stored spend stays as it was, its re-send count
  unchanged. The library does not ask about a spend stored before any hook was set (a 0.1 one): the pass's own
  admission above holds the lease and the schema-9 record. A locked wallet's pass still scans; its hooked re-sends
  wait for the lease at `admit`.
- **Without the hook** nothing is sent: `shielded_send`, `unshield_to_core` and `unshield_to_platform` are `platform.unavailable` before any
  quote, any address is issued, the grant or any key, no pass is admitted, and a coordinator whose hook did not set is not
  handed to any call (the next call sets it or fails the same way).
- **A refused spend** (`shielded.spend_refused`, "The payment was not sent"): the engine refused it before its first
  broadcast, or the library refused the key set as not the account's before it selected, built or stored anything.
  Nothing left the wallet; the lease keeps the quote it charged when the key set was released.
- **A first send that fails after the library stored the spend** proves nothing about whether it went out, and does
  not say the library let go of it. Whatever the failure was, the call returns `pending`, never an error, in two
  cases. The library still holds the signed transition, armed (it could not write the spend's end), so a later pass
  may send it: `ShieldedSpendOutcome{state: pending, unresolved}` with that record. Or the library ended the spend
  with no verdict and holds its notes: `{state: pending, unresolved: null}`. An error is returned only when the
  library holds neither: no new stored transition and no new held notes (it freed the notes, or never stored the
  spend). When either cannot be read the call is
  `platform.broadcast_unknown{artifact: "shielded transfer"}` (or `"shielded withdraw"`): the payment may still go
  through. The engine releases such notes only as "Refused first sends" below says.
- The marker of a spend the library kept no record of (schema 10, "Unrecorded spends" below) is still written and gates
  as below. The schema-9 journal row is written only for a spend stored before any hook was set, at pass admission.
- **The library's outcomes (version 71).** At the end of each pass and when it opens `shielded.sqlite`, the engine
  reads the outcome the library recorded for each ended spend (its disposition) into the spend's artifact by
  Platform's hash of the transition, and only then acknowledges it, which lets the library drop the outcome and its
  hold on the notes. A crash between the two repeats both. `NotExecuted` (nothing was sent, the notes are free) reads
  not executed and is acknowledged, also for a spend the hook refused (it has no artifact). `Executed` reads executed
  and is acknowledged once each note it holds reads spent in the journal (the wallet store took that spent state), so
  no note it held becomes selectable while the wallet store could still read it unspent; until then each later pass
  checks again. If the journal never took that spent state (a failed write), it stays held, and Close Wallet refused,
  until Tools ▸ Repair. `Unresolved` reads unresolved (being confirmed) and is never acknowledged by the engine: its notes
  stay held until a later scan or the user settles it. The one exception is a refused first send
  (`Unresolved(Cancelled)`), which the engine settles and acknowledges only as "Refused first sends" below says. One the library could not attribute (`Unattributable`) whose
  history row reads `confirmed` reads executed, never failed: it is no proof, so it is not acknowledged either, nothing
  of it is re-sent or rebuilt, and no gate (`confirm_unrecorded` included) is relaxed by it. An outcome this build
  cannot read is acknowledged by its key only once each note it holds reads spent in the journal (its artifact reads
  unresolved, and the hook no longer admits a send of it); until then the wallet's other outcomes wait. One that lists
  no notes, or whose note list cannot be read, is never acknowledged by the engine: the wallet's other outcomes wait
  for Tools ▸ Repair. An outcome of a spend with no artifact (a spend stored
  before any hook was set) or with an unclassified one waits, as does every outcome while the journal is unavailable.
  So Close Wallet and a switch stay refused (DEC-1046, below) only while an outcome is not acknowledged.
- **Refused first sends (#444).** Platform refusing a spend at its first broadcast proves nothing: the library
  records it `Unresolved(Cancelled)` and holds its notes, since the spend may still execute. A Shielded-funded
  identity create is not settled here: its registration's own evidence settles it (§7 item 114). At each pass the
  engine settles such a spend only on proved evidence, ordered by chain height and never by a clock:
  - *not executed* (its artifact `not_executed`, the library's disposition kept, then acknowledged, so its notes no
    other spend has spent are spendable again), on either of two proofs:
    - absence: its anchor proved absent from the anchors tree at a height above the one it was proved recorded at
      (kept by the dispatch hook's read, or by a later pass's anchors read that found it still recorded, whatever that
      pass's nullifier read gave; only an SPV-verified read keeps one, the trusted-only toggle notwithstanding), each
      nullifier it publishes proved unspent at or above that read's height, and each note it holds known unspent to
      the library and not flagged spent in the journal. The anchors read's block time must also be more than 45
      minutes after the refusal (an extra hold only);
    - a mixed result: some but not all of its nullifiers proved spent in one complete, verified read (a transition
      inserts all of them at once, so it never can execute), once each held note read spent is spent in the library
      and durably in the journal. This needs no anchors read and no recorded height;
  - *executed* (its artifact `executed`, acknowledged once its notes read spent in the journal): every nullifier it
    publishes proved spent. Only when one of them is a padding action's, which no other spend can publish, does it
    prove this transition executed: then its payout reads sent and its unshield's move done; without one (another
    device may have spent the same notes) both stay as they were before it settled;
  - otherwise it stays held: on the absence proof, a spend with no height its anchor was proved recorded at (one
    sent by an earlier build, or after an unverified hook read), or an absence at or below that height; on either, a
    read that fails, is incomplete, or whose proof used quorum keys that are not
    SPV-verified (unless the trusted-only toggle is on), and any contradiction. Nothing transient or ambiguous frees a
    note. A failed nullifier read holds only the spends it covered. A release raises the Shielded change.

  Its history row reads `pending` with the refusal `held` ("may still go through") from the refusal on, `failed` with
  `released` once settled not executed and acknowledged, `confirmed` once settled executed with a padding nullifier
  (proof of this transition), and `unknown` once settled executed without one, or acknowledged while unresolved (a
  consumed create): its notes were spent, perhaps by another device's spend. While the library's
  outcomes or the journal cannot be read, and while a dispatched spend's artifact is not reconciled, a `failed` row
  reads `pending` and `held`: it is never shown failed while it may still execute.
- **No way back.** Once a build with the hook has run on a data directory, a build on a platform-wallet older than
  the hooked one must not open that directory: it knows neither the unsent mark of a stored spend nor the outcomes
  the hooked library recorded.

**Closing with an unresolved spend (DEC-1046).** At the pin, removing a wallet from platform-wallet's manager deletes its
stored transitions and reservations (`remove_wallet` → `unregister_wallet` → `purge_wallet`, `wallet_lifecycle.rs:847`,
`coordinator.rs:878-902`, `file_store.rs:880-901`), and the library has no detach. A wallet holds such a spend while
the library stores a record of it (one stored under the dispatch hook and not sent yet included), or keeps an
`Executed` or `Unresolved` outcome of one that the engine has not acknowledged (version 69): removing the wallet would
hand that outcome's hold on its notes to the next scan instead of the acknowledgement. A `NotExecuted` outcome holds
nothing. So while a wallet holds such a spend:
Close Wallet (`unload_wallet`) and an in-app network close or switch (`close_network`) are refused with the engine code
`shielded_spend_unresolved`, "a shielded payment is still being confirmed; wait, or quit and reopen the app", and change
nothing (dw-app keeps the network active and its drafts); a restore's rollback keeps the wallet. The close's check and
its commit are one step: a signing shielded call (`shielded_send`, `unshield_to_core`, `shield_from_core`,
`resume_shield`) or a wallet load that arrives meanwhile waits for it, then fails with the session closed if the close
went ahead; a signing call already running refuses the close, while a wallet load already running is waited for (up to
30 s, then the close is refused with `wallet`, "a wallet is still opening; close the network once it is open"). The
shielded store's first open, which rehydrates its stored spends (the supervisor's start, or the session's first
shielded call), is admitted as a load is: one running is waited for, and one that starts after the check fails with
`network_not_open`. So a close or switch that succeeds leaves no spend unresolved. From the start of a close (an in-app
one once it goes ahead, and the quit), and while a lock, a wallet's revocation or the close waits for a shielded pass
in flight, the dispatch hook refuses whatever it is asked (version 69): a spend the library stored but has not sent
yet is refused before its first broadcast, so the library records it `NotExecuted(Refused)` and frees its notes, and
the call returns `shielded.spend_refused` ("The payment was not sent"); a pass in flight re-sends nothing more, each
spend keeping its re-send count. The hook checks again right before it writes a spend's artifact; a dispatch already
past that check completes, and the close waits for its call. A quit sets this on every open session before it closes
the first. App quit (`shutdown`)
is never refused: it seals and drains as any close, then leaves that wallet loaded in the sealed manager, which runs
nothing more. Its stores are committed (WAL), not closed: wallet.sqlite writes commit inline (the persister's
`Immediate` mode), the close flushes the wallet once more (a failed flush is logged, not returned), and the library
writes a spend's record to the shielded store before the spend returns, best-effort at the pin (`arm_redrive_record`,
`operations.rs:2983`: a failed write is logged, and that spend then has no stored transition to re-send; the engine
then keeps its own marker, below). The connections stay open until the process exits, so their last WAL
checkpoint does not run; the WAL replays at the next open. The next launch rehydrates the spend as pending,
reservations and all: its stored transition, decodable as the library's re-send decodes it, its `unresolved_spends`
entry and its journal record (not its history row, above). dw-ffi, frozen in 0.1, reports `shielded_spend_unresolved`
as `wallet` (`EngineError`) or `internal` (`WalletError`), with the same detail. Removing the wallet (the
user's `remove_wallet`, under its wipe grant) is refused the same way while it holds such a spend (Q86 Q-PURGE C2), and
also while `shielded.sqlite` has a `shielded_pending_spends` row of the wallet, read from disk so a store not opened
this session counts, or cannot be read: `shielded_spend_unresolved` with data `shieldedHold`, `inFlight` (a stored or
reserved spend) or `carriedOver` (a DEC-1057 or fork-held mark, or a marker, journal, outcome or store that does not
read, or a row the open store did not load), checked after the grant is checked and before anything of the wallet is
revoked, redeemed or deleted, and again before its vault records go. A fork disposition the open's drain moved into
the journal (`shielded_drained_hold`) does not refuse it: the removal leaves those rows, a later bind of the wallet
holds their notes again, and the dispatch hook refuses any spend of them. Item 1,
on the fork line, replaces this with an upstream detach.

**While the dispatch journal is unavailable** (version 69: `dispatch.sqlite` could not be opened or is of a newer
schema; the session still opens), the calls that change which wallets the session knows are refused with `storage`
("the dispatch journal is unavailable") before anything of them is stored, deleted or consumed, as a leased First is:
`remove_wallet` (before the grant is checked or redeemed), `import_wallet` and every other seed import (the Dash Core
file imports), `import_watch_only` and `restore_backup` (before any bundle is opened, so no passphrase is counted).
Otherwise a removal could not archive the wallet's journal rows, and an import could reappear under an id whose rows
the journal never classified. Creating a wallet (`create_wallet`, a new id) is not refused.

**Unrecorded spends (DEC-1057).** When the library could not write a pending spend's record (its result unknown and no
`unresolved` in the outcome), the spend's notes are reserved in memory only (`file_store.rs:572`, `mark_pending`) and
read unspent once the session ends, though the payment may still go through. Before such a send or unshield returns,
the engine writes its own marker in `dispatch.sqlite` (schema 10, `shielded_unrecorded` and
`shielded_unrecorded_nullifier`; the whole file runs `synchronous=FULL`): the wallet, the spend's history row, its
anchor and the nullifiers of the notes it spent, read from the library's reservations (`stale_pending_spends`). A
marker whose write fails turns the outcome into `platform.broadcast_unknown{artifact: "shielded send"}` (or
`"shielded unshield"`): the payment may still go through. A marked wallet counts as holding an unresolved spend: Close
Wallet and a network close or switch are refused with `shielded_spend_unresolved` as above, and a restore's rollback
keeps it. `shielded_status.unrecorded_spends` names each marker (`activity_id`, `since`). While one stands, every
`shielded_send` and `unshield_to_core` of that wallet, in the session that wrote it or after a relaunch, needs
`confirm_unrecorded: true`, else it is refused with `shielded.unrecorded_spend`, "a shielded payment from before the
restart may still go through; confirm to send anyway", before any quote, note selection or key use. Shields
(`shield_from_core`, `resume_shield`) are not gated. A marker clears only when the wallet's store receives a proved
scan's `nullifiers_spent` covering every one of its nullifiers (spent notes found by the sync pass, or a later spend's
proved result); a partial set clears nothing. Nothing else does: the user's `remove_wallet` is refused while one
stands (above).

**Still syncing (DEC-1058 #4).** A shielded call refused for something that is not established yet, a wait rather than
a Platform failure, is `shielded.not_synced{reason}`, never a Platform refusal, so the UI shows "Shielded is still syncing; try again
when it finishes", not "Dash Platform did not answer". `reason` (`ShieldedSyncWait`, the binding's `data.reason`):
`account` (the viewing key is not bound, a first bind needing the vault unlocked, or the notes are neither restored nor
scanned: `ShieldedStatus.ready` false. **Exception, for now:** `account` is also returned when a first bind finds the
vault locked or mixing-only, or the wallet watch-only, so that the viewing key cannot be read. That does not clear on its
own: it needs the user to unlock, or (watch-only) is not supported. 0.1.x gives it a distinct refusal); `tree` (a spend found no anchor Platform recorded for its notes, platform-wallet
`ShieldedNoRecordedAnchor`, `operations.rs:2736`, "wait for the next shielded sync"); `journal` (the dispatch journal is
not read: shields, sends and unshields fail closed without it. A session reads it before it opens, so a host sees this
only from a closing session; the DEC-1057 "until the journal is read" window does not reach hosts. One that cannot be
read, being unopenable or of a newer schema, is `platform.unavailable`, which does not clear); `core` (a shield's
asset lock waits for a running SPV to catch up or for Platform writes to stop waiting for masternode sync, the funding
hold a top-up reports as `platform.context_unavailable`, which a stopped SPV still is); `startup` (a shield's funding
waits for the wallet's DashPay bring-up while it runs; one that ended without Platform's answers, none, partial, or
discovery failed locally, is `platform.unavailable`: only a run again changes it, which the call asks for). Keeping
their codes: a locked vault for a funding (`platform.signer_unavailable`), Platform unreachable (`platform.unavailable`),
a shielded sync pass that holds a spend off past 60 s (`platform.unavailable`: the pass waits on Platform), and a witness the tree cannot give (platform-wallet `ShieldedMerkleWitnessUnavailable`,
`operations.rs:2649-2711`, internal).

**Shield locks.** A shield's asset lock spends at most 50 coins: an InstantSend proof carries the whole transaction and
stops fitting a transition from about 65 inputs. An apply refused before the lock's credit key signed its transition
is `NotApplied`: nothing reached Platform. A lock whose consumption is unknown ("Checking": the apply failed after its
transition was signed, Platform answered "already consumed", which proves nothing, or a restore read one of the
wallet's shield locks back from the chain) stays in `pending_shields` with `consumption_unknown`, recorded in
`app.sqlite` across restarts, until Platform's proof: of an apply (the original call's, or `resume_shield`, "Check
again"), or of the lock's use. No unproved refusal, no missing record and no user's word settles it (DEC-1045, SR1).
**A lock Platform proved used** (its spent-lock tree, for the exact outpoint) was used by this phrase, whose one-time
credit key alone can. That settles the wallet's own move into Shielded (`shield_used.rs`; DEC-1045 amended 2026-12-23).
It does not settle a payment to someone: the transition names the recipient, not the lock, so another device of the
phrase may have finished the lock to itself. A payment is settled only when, after a whole scan made once the lock was
used, the wallet's sent notes hold one to that recipient of exactly what the payment delivers that no other payment
accounts for (settled ones, those from before the payment, and every spend of the Shielded balance in this install's
journal, whose own notes its activity id proves whatever became of its row), one for each open payment like it, and the wallet itself holds no note the lock could have made. A settled payment like it whose own note is not named accounts for one not known before this payment. One signed before this payment does not where a note known then can be its own; where the notes from before that one were not kept, any known then may be. Where the notes from before the open payment were kept, a payment whose lock Platform proved partly used, and proves used up now, accounts for none: it made none. That proof is asked for at each look, under the wallet's shielded lock, for at most 5 seconds for all such payments together; one whose proof did not come in time counts as before, and the look then has no result unless it finds the payment's note. No note settles a payment that itself made none, whether or not the notes from before it were kept. The note's row then names the payment. Without
that it stays pending with `used: true`, which says only that nothing shows its arrival. A history row the scan derived tells nothing of one note (it holds whatever one batch found), so each note is judged by itself. The proved state is read before
"Check again" signs (a used lock is never signed for), after an apply with no proved answer, and by a background check
of this install's open shields, which signs nothing, reads each at most every 10 minutes (30 seconds after a look whose scan could not run), and scans once for a payment it finds used, ending that scan for a spend that waits and holding none of the wallet's locks meanwhile. After that it asks and scans no more for that payment: it looks for the note that shows its arrival among what the wallet's ordinary sync passes find. A pending lock blocks no
new shield once its consumption is unknown, since it may never settle; a new shield funds a new lock from the Core balance, never that outpoint. The UI shows it as
"Checking" with a detail such as "This amount may already be in your shielded balance. Choose Check again to confirm it.", so
nobody reads the amount as available twice. A resume ("Check again") signs a new bundle (the pin keeps no shield bytes
to re-send) for the identical asset-lock outpoint, with any proof the library derives for that outpoint, and never takes
a new lock, new funding or other coins (DEC-1045 (b) as widened by DEC-1051): the engine hands platform-wallet only
`FromExistingAssetLock{out_point}` of the tracked lock. The proof need not be the first apply's. At the pin
(`rs-platform-wallet/src/wallet/`) it is the tracked row's proof, upgraded to the outpoint's ChainLock proof once the
lock is chain-locked locally (`asset_lock/orchestration.rs:701` → `sync/recovery.rs:1693` → `sync/proof.rs:443-455`); a
ChainLock proof after the InstantSend wait timed out (`shielded/fund_from_asset_lock.rs:245-262`) or after Platform
refused the InstantSend one (`:396-433`); the ChainLock proof persisted on an "already consumed" report, the row then
`RecoveredFromChain` (`asset_lock/orchestration.rs:345-411`, `sync/tracking.rs:386`); or, after Platform refused a
ChainLock proof, the record's InstantSend proof, another ChainLock proof, or none until the next resume derives one
(`fund_from_asset_lock.rs:441-445` → `sync/tracking.rs:564-620`). Within one call the ChainLock-height retries sign
fresh bundles of the same outpoint and proof (`:378`, `:416`). Safety rests on the outpoint: Platform executes at most
one shield of it (rs-drive-abci `shield_from_asset_lock/transform_into_action/v1/mod.rs:126-138` →
`asset_lock/proof/verify_is_not_spent/v0/mod.rs:30-55`). A recovered lock no shield step signed is
history. Nothing stops a shield partway: no close or
engine timeout drops the call between the lock and its apply, and a lock built and broadcast but not applied is found
again after a restart (the step's signed-lock record, the library's tracked row, or SPV's recovery of it) and pends for
`resume_shield`.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `shielded_status()` | async | `ShieldedStatus`: `active`, `protocol_version`, `activation_version`, then, when active, `ready` (keys bound and the ledger restored or scanned), `balance` (spendable credits), `unseen` (credits the wallet's own operations left or brought it whose notes no pass has found yet, such as a payment's change; not in `balance`; 0 once a pass found them, once the wallet has scanned an hour of blocks past the operation without them, or while not `ready`; an operation this device recorded before the app's last start counts too, as the first scan can end at a node that lacks its block, unless Platform's proved block time is more than three days past it; `None` while the notes can't be read or what an operation spent isn't among them; after a move's refresh or a start's first scan, while it isn't 0, the engine looks at Platform's note count again after 3, 5 and 10 s, and scans only where it has grown), `pending` (credits of pending activity), `pending_shields` (empty until the dispatch journal is read), `unresolved_spends`, (version 97) `held_spends` (the spends the library resolved with no proof of either outcome, whose notes it holds: each may still go through) and `held` (credits of the unspent notes they hold, each note once, not in `balance`; 0 with no hold). Both are read only, and a read of them that fails shows no hold. Then `synced_index` (the note-tree position scanned to), `last_sync_at`, `syncing`, `prover_ready`, `account` (`ShieldedAccount`: `bound`, or what holds the first bind of the viewing key: `binding` while a pass holds it back, `locked` and `mixing_only` until a full unlock, `watch_only` for good; `None` while not active; once bound the receive address reads before any scan), `scan` (`ShieldedScanProgress { checked, total }`: the running pass's network-wide progress through the pool's note tree, `None` between passes and before a batch proved the pool's size) and `last_pass_failed` (the wallet's last pass this session failed, until one succeeds), (version 119) `last_pass_failure_reason` (optional: why a local safety hold paused that pass); and, active or not, `unrecorded_spends` (DEC-1057, above) and `spends_available` (version 103; the engine's `keyset_spends`: false in this build on every network but testnet until a funds review of the key set path, version 104, where `shielded_send`, both unshields and `contact_pay` from Shielded, and their quotes, refuse `platform.unavailable` before any proof, and so do a new shield and its quote (`shield_quote`, `shield_from_core`, `shield_mixed_quote`, `shield_mixed_coins`), `platform_shield_quote` and `shielded_receive_address`; `resume_shield` and Repair's finish do not). Reads local state only: an inactive network is a status, not an error. `wallet_not_found` for a wallet the session does not hold. | `ShieldedError` |
| `shielded_sync_info()` | async | `ShieldedSyncInfo` for the status bar, Sync progress and Receive, read with no read of the note store and no bind, so it answers while a pass holds the store (a first scan holds it to the end): `active` (as `shielded_status`, and the session runs with Platform), `account` (`bound` from the wallet's keys; else, with no prompt, `watch_only` for a wallet without a seed, `locked` or `mixing_only` for the vault's state, and `binding` for a key the next `shielded_status` binds; `None` while not active), `established` (a pass scanned the account this session, or a `shielded_status` found it `ready`), `used` (this device found Dash in the wallet's Shielded balance, or recorded an operation of it that didn't fail, in this session or an earlier one; `None` while the records can't be read), `looked_before` (a pass scanned all of the account on this device, in this session or an earlier one; `None` while that can't be read), `syncing`, `scan`, `last_pass_failed`, (version 119) the optional `last_pass_failure_reason` and, active or not, `spends_available` (version 103; as `shielded_status`'s, so Receive can hold the address without waiting for a status read). `wallet_not_found` for a wallet the session does not hold. | `ShieldedError` |
| `shielded_sync()` | async | Runs a network-wide pass now (bypassing the 30 s skip), then returns `shielded_status`. The gate; `platform.unavailable` while the Platform side is not running. Since version 119 it returns a storage error when imported spend history cannot be kept and a pending spend lacks a row. The pass stays paused and the reason is reported for every wallet on that network. | `ShieldedError` |
| `shielded_receive_address()` | async | `ShieldedAddress{address, account}`: the account's default payment address, bech32m (`dash1z…`/`tdash1z…`, dpp `OrchardAddress::to_bech32m_string`), for "Receive" and its QR. While `spends_available` is false, `platform.unavailable` first, a bound key's address included (version 103, §7 item 111). The gate; `shielded.not_synced{account}` until the keys are bound. | `ShieldedError` |
| `shielded_fundraising()` | async | `ShieldedFundraising{address, account, diversifier_index, received_notes}`: the Shielded balance's fundraising address, the account's external payment address at diversifier index 1 (deterministic, so a restore gives it again; never the default address, which the account's spends take change to), bech32m as `shielded_receive_address`; `received_notes` counts the account's notes, not the identities' tip accounts' (each has a viewing key of its own), in the library's note store (the one the balance and spends read), spent ones included, each once: what the viewing key shows today. They are payments into the balance and the change the account's own spends return to its default address, which the store cannot tell from a payment to that address, so the key shows when the account spends and what it keeps. For a payment from or to another shielded address it does not show who paid or whom the payment goes to: it cannot decrypt the other recipient's output, though the change it does decrypt, with the transition's public fee and an input it knows, can give the amount away. A move into the pool from Core, a Platform address or an identity (`ShieldFromAssetLock`, whose asset lock proof names the funding Core transaction, `Shield`, `ShieldFromIdentity`) is public, with its source and amount, and its output, which the key decrypts, ties it to the account; the wallet's own shields pay the account's default address. A move out of the pool to a Core or Platform address or an identity (unshield, withdrawal, identity registration or top-up) is public, with its destination and amount, and its change, which the key decrypts, ties it to the account. The key also decrypts the account's notes in the shielded token pools the library scans with the same account keys; `received_notes` counts the credit pool's notes only. The key holds the account's diversifier key (`dk`) as well as its `ivk`, so its holder can test any shielded address and learn whether it is the account's: whoever has another of the account's addresses (the default one Receive shows, a payment request's) can tell it and the fundraising address are one wallet's. The store keeps its notes in memory and each launch scans the pool again, so `received_notes` is `None` until a pass completed this session (never a 0 that was not read); a running pass holds the store, so the call waits for it. It does not come from `shielded_history`, whose scan-derived rows group a batch's notes into one row and are not kept across a restart. A note paid to it is the account's like any other: the scan finds it through the incoming viewing key and every read and spend works on the account's notes. The refusals of `shielded_receive_address` first; then `shielded.not_synced{account}` while the wallet's store holds no viewing key for the account; `internal` when the stored key's address is not the bound account's (the address is given only once the live account owns it). | `ShieldedError` |
| `reveal_shielded_viewing_key(grant)` | async | `ShieldedViewingKey{key}`: the account's external-scope incoming viewing key (`dk ‖ ivk`, 64 bytes) in bech32m, `dashivk1…` on mainnet and `tdashivk1…` elsewhere, derived from the seed under `grant`, a `revealSecret` grant for this wallet that the call consumes, as the recovery phrase is. Secret: not in `Debug`, never logged. `platform.grant_invalid` for another grant, `platform.signer_unavailable` while the vault cannot give the seed (locked, or a watch-only wallet). | `ShieldedError` |
| `shielded_new_address()` | async | `ShieldedAddress` as `shielded_receive_address`, at a random diversifier of the same account: another address on every call, for Receive's "New address". Nothing is stored: a scan, a restore's too, finds what is paid to it through the account's viewing key. The refusals of `shielded_receive_address`. | `ShieldedError` |
| `shield_quote(amount)` | async | `ShieldQuote` for `amount` (`FundAmount`, §2.12): the lock's fee bound and total in duffs, Platform's flat `pool_fee_credits` for the shield, the `credits` the balance gains, and the `grant` (`max_duffs` = total). The gate; `shielded.below_minimum{min}` for a lock whose credits do not clear the pool fee (`min` in duffs); `shielded.funding_insufficient{needed, available, held, held_reason}` above the spendable Core balance; `shielded.coins_locked` under the registration funding policy; `shielded.too_many_inputs{inputs, max}` when the fewest coins that cover the lock are more than 50 ("combine coins first"); `shielded.shield_pending{txid}` while an earlier shield is not applied; `shielded.not_synced{journal}` while the dispatch journal is not read (only a closing session's, §2.13) (`platform.unavailable` if it cannot be). An earlier unresolved shield returns `platform.broadcast_unknown{artifact}` or `platform.will_be_sent{artifact}` for a typed quote that would pass or report a shortfall or locked coins, and for a Core Max that would report locked coins or fall below the minimum. `max` is `None`. **Core Max (`All`, version 72, §7 item 92):** as `platform_fund_quote(All)`'s, with the pool fee: `credits` = `duffs` × 1000 − `pool_fee_credits`, and the floor the pool's (`pool_fee_credits` / 1000 + 1 duffs); the refusals are `shielded.mixing_active`, `shielded.move_running`, `shielded.coins_locked`, `shielded.too_many_inputs{inputs, max}`, `shielded.below_minimum{min, max}` (`max` as `platform_fund_quote(All)`'s), `shielded.shield_pending{txid}` and `shielded.not_synced{journal}`. | `ShieldedError` |
| `shield_payment_quote(to, amount_duffs, coins)` | async | Pay a Shielded address from Core. `to` must be an Orchard address for this network (`shielded.invalid_address`); `amount_duffs` is the positive amount to deliver, not the lock value. As `shield_quote` for that amount plus the pool fee rounded up to whole duffs. The quote includes the Core fee in `total_duffs`; `credits` is the recipient’s net amount. No Shielded balance is needed. With `coins` (coin control) the lock is funded from those coins alone: the fee bound is that of a lock spending them all, holds on other coins do not count, and `payment_plan` also binds the set. `shielded.coins_locked` when a chosen coin cannot fund an asset lock (not final, a denomination, locked, reserved or not the wallet's), `shielded.funding_insufficient{needed, available}` with `available` their sum when they do not cover it, `shielded.too_many_inputs{inputs, max}` when the lock would need more of them than one lock spends. While an earlier step of the Dash wallet into Shielded, a payment or a move, may have been sent or is still to be, the quote is refused with `shielded.earlier_step{artifact, sending}`, also where that step holds the coins missing here. | `ShieldedError` |
| `shield_payment(to, amount_duffs, grant, coins, payee, accept_earlier)` | async | `shielded.earlier_step` as the quote, before the grant is used and before anything is recorded, held or signed; for a step that another call began only after those checks, unsigned too, but with the grant used. `platform.broadcast_unknown` and `platform.will_be_sent` name this payment's own step alone, also to a later call under the same grant, whatever else is open. Requires a single-use `ShieldPayment` grant for this wallet with `max_duffs` equal to the debit and `plan` equal to the quote’s `payment_plan` (network, recipient, amount and fees, and the chosen coins when `coins` is given). With `coins` the lock spends only those: under the wallet's coin fence every other funding coin is kept out of the library's selection by unstored locks, the signer signs chosen coins alone (any other input is `shielded.coins_changed` before a signature), the lock takes as many of them as the amount needs and its change returns to the BIP44 change chain. Funding grants and leases are not accepted. The wallet keeps the salted recipient with the signed funding evidence (`shield/pay-<hash>/funding`) across wallet removal. `PendingShield.recipient` and `payment_plan` identify the only allowed resume, with a fresh `ShieldPayment` grant for one duff. Missing or invalid metadata pauses only that row (`recipient_unavailable`). `payee` (`ShieldPayee`: base58 identity and optional DPNS username, else `invalid_argument` before any signature) is display only: it is kept beside the dispatch mark in the same write, keyed by the payment step, and names the payment as `PendingShield.recipient_user`, the paid row's `contact` (`paid_from_core`) and its Core record's `counterparty`; a payment kept without one names only its address. Generic recovery excludes these payments. A seed-only restore cannot infer the recipient: Repair skips the lock and an explicit decision to recover to this wallet requires its outpoint-specific `shield_recovery_plan`. | `ShieldedError` |
| `earlier_payments(to, payee)` | async | The Dash wallet's payments to the person at `to` (the same address, or the identity of `payee`; without `to`, where they publish no Shielded address, the identity alone) whose result is not known, or whose arrival the user is still to be told of, and that stand between them and a new payment, oldest first, each `EarlierPayment{txid, duffs, state, from, unsure, abandoned}`; empty where none does. `from`: the balance it was paid from. `unsure`: the records don't say that it was to the person. `abandoned`: one of `abandoned_payments`, which says what became of it since. `duffs` is what its recipient gets, the lock less the pool's fee; none where that is not known. `Finish`: it may still go through and `payee`'s new payment waits until `resume_shield` finished it. `Syncing`: the same while the wallet still syncs and has no record of its lock. `Warn`: it may still go through, and the new payment goes once the user was warned: one to an address alone, one to an address `payee` no longer receives at, or may not (no `to`), one the wallet can't finish, one that may have been to them as its notes don't say to whom (without `duffs`), or one with a later payment to the person that Platform's proof doesn't say it refused, one that may be later (a scan's, with no date) or a later one whose recipient this install's records no longer say; also an abandoned payment to `payee`, or one from the Shielded balance that may still go through (`abandoned_payments`). `Arrived`: it arrived, or it is an abandoned one that confirmed after all, and the user, who may think that it did not, is still to be told (`answer_earlier_payment`): the next payment to the person, at any of their addresses (`check_payee`), is refused with `shielded.earlier_arrived`; it asks nothing and is listed until they saw it. `Unconfirmed`: its Dash was used and nothing shows its arrival (`answer_earlier_payment`). `Unchecked`: no proved answer in time, or none about something that counts for it, or no record of a used one's lock while the wallet still syncs. Only payments of this install's journal that are not settled ask Platform (all at once) and scan the pool (once, and before that where it was not scanned since the app started), 30 seconds at most in all once the wallet's one Shielded lock is free (another Shielded payment or move holds it while it runs); one found arrived is settled. One that was never sent asks for nothing and holds only a username; of a payment made by a version that did not keep that (no `marked:<step>` beside its recipient) nothing says so, and it counts as sent. One Platform proved partly used stands in no way, and neither does one answered for, unless it can't be checked now (`Unchecked`); neither asks anything about itself. An empty list is an answer: it is given only once the records were read (`shielded.not_synced{journal}` while they are, 30 seconds at most, `shielded.earlier_unchecked` where they can't be). Where they name no such payment to the person it comes from them alone: it waits for no other call and needs no open Shielded store. | `ShieldedError` |
| `check_payee(payee, accept_earlier)` | async | Whether a payment to `payee` may go now, whichever of their addresses it is to: `KnownPayee{identity, shielded, dash}`, a username's identity or a contact's, and the Shielded and Dash address they publish where they were read; `accept_earlier` names the `Warn` payments the user was warned of. It answers as `shield_payment` does before its grant is used: `shielded.earlier_open`, `shielded.earlier_unconfirmed`, `shielded.earlier_unchecked` or `shielded.earlier_arrived` for an earlier payment of the Dash wallet to them at their Shielded address, or an abandoned one to them (`abandoned_payments`). `TxDraft.prepare` and `create_unsigned` of a draft with a payee (m1 `set_payee`), `contact_pay` and `platform_send` ask the same, and hold off every other payment to a Shielded address until they are prepared. This is to ask before anything is moved or approved. A payment to someone with no earlier one that is open or to be told of asks no network and waits for no other call. While the dispatch journal is being read it waits, 30 seconds at most (`shielded.not_synced{journal}`); where the journal can't be read it answers `shielded.earlier_unchecked`. | `ShieldedError` |
| `abandoned_payments(to, payee)` | async | The abandoned payments that stand between the user and a new one to the Dash addresses `to`, or to `payee` at any of theirs, whichever balance pays: each `AbandonedPayment{txid, duffs, to, arrived, from, unsure, unread}` (`unread`: the records of the open payments from the Shielded balance can't be read, and this entry, whose id is all zeros, stands for them; a payment to an address alone is refused `shielded.earlier_unchecked` with that id until the user accepts it, unless the wallet has no secret of its own, and so no Shielded balance), `duffs` what it pays them (none where its note does not open, or while the rules that a payout's fee follows aren't known), `to` the asked address it pays, none where it is to another one of `payee`'s. One counts while it can still confirm: until a coin that it, or an unconfirmed payment it builds on, spends went into a ChainLocked block with another payment. `arrived`: it is in a block or InstantSend-locked. Whom a payment was to is its address, a contact's account, or the identity of `payee` kept with the payment (`paid-to:<txid>` in the wallet's settings, sealed as `shielded_metadata.rs` seals, written before the hand-off). Each call that pays refuses the same before its approval is used, `shielded.earlier_open` for one not in `accept_earlier` and `shielded.earlier_arrived` for one that arrived: a draft with `set_payee` (m1; not where it spends one of the abandoned one's coins, as only one of the two can confirm; again at its first broadcast), `route_begin` (once, before its first step), `contact_pay`, `platform_send`, `shielded_send`, `shield_payment`. Also the payments from the Shielded balance that may still go through (`from: Shielded`, `txid` the activity id): each that the dispatch journal has not settled and of whose notes one reads unspent, to one of `to` or to `payee` as its Activity row and the username kept with it say; one whose records don't say whom it paid is listed for whoever is paid next (`unsure`, `duffs` where recorded). It is read from `app.sqlite` alone, whatever the Shielded store does, and a payment that is being sent is waited for, no longer than a look takes. One that no pass can settle is asked about until a new payment went past it. An Abandon the user asks for waits until such a payment is on record or was handed over, and such a payment for an Abandon that runs. `abandoned-ask:<txid>` in the wallet's settings keeps what was said, as words: `tell` is written with the abandon's marks, `seen` once the user saw the arrival (for all its recipients), and the number of each output to whose recipient a payment past `accept_earlier` went out; it goes when the payment is sent again. A gift card, swap or payment request pays an address of its own. Asks no network; without an abandoned payment it reads nothing from disk. Where the wallet's marks of abandoned payments didn't load, each of these calls reads them again, and is an error while they don't read. | `ShieldedError` |
| `earlier_warned(to, payee, txids)` | async | Send showed the warning of the `Warn` payments `txids` to that person: that is noted, whatever the user chooses then, so one of them that arrives is told as below. Only of payments of the wallet to that person, by its own records, read once no other Shielded payment or move of the wallet runs: also of one recorded as arrived since it was listed, but not of one that a new payment went past (`accept_earlier`) or a Finish sent, not of a refused one, not over an answer, and nothing for a txid that is none of them. It asks no network, signs, sends and settles nothing. The page waits for no answer and shows no error; the next warning notes it again. | `ShieldedError` |
| `answer_earlier_payment(txid, arrived)` | async | Keeps whether the user says that the payment arrived. `arrived: true` of an abandoned payment (`abandoned_payments`) says that they saw its arrival: `Shown`. For any other it looks first: `PaymentArrival::Shown` when the pool shows that it did (settled; after `arrived: true` an earlier answer that it had not is corrected), `shielded.earlier_open` while Platform proves its lock unused or only partly used, also once that rest was recovered, `shielded.earlier_unchecked` without a proved answer; no answer is kept then. Of a payment whose recipient the records don't say, `arrived: false` is kept also while its lock is unused: nothing asks about it any more, and `resume_shield` refuses it (`platform.unavailable`). Once the app said that its result is open or that it is not confirmed (`ConsumptionUnknown` of `shield_payment` or `resume_shield`, `PendingShield.consumption_unknown` or `used`, the first `EarlierState` but `Warn`, `earlier_warned`, a refusal that names it, a `resume_shield` that failed, with `NotApplied` or any error but `shielded.paid_since`, when an earlier try may have been sent; not of one never sent, which only its Finish can send, but by `earlier_warned`, nor of one proved refused or one that is only on its way), after `arrived: false`, noted before the look (an error where that fails), or after a kept answer that it had not, one that did arrive refuses the next payment to the person from either balance with `shielded.earlier_arrived`, whatever became of the look and also after a restart, until `arrived: true` says that the user saw that it arrived. Where such a note can't be stored, it stands all the same while the app runs, for that wallet on that network, until its removal: whoever reads the note reads that too, what ends or changes the note ends or changes it too, and it is stored with the next look, never once the user saw the arrival. Else `Said`: an entry `{arrived, at}` is added to the payment's list (`said:<txid>` in the shield dispatch scope), whose last one stands (`PendingShield.said`). Either answer frees the person for payments from both balances. It signs, sends and settles nothing, and the payment goes on needing a note of its own. | `ShieldedError` |
| `shield_from_core(amount, grant, progress_id)` | async | Core → Shielded: the quote's refusals, then under the `Shield` lease an asset lock of `duffs` from the Core balance (funding type `AssetLockShieldedAddressTopUp`, step `shield/<k>/funding`, held at most once as a top-up's is), then Platform's ShieldFromAssetLock of the proved lock to the account's own address (the lock's credits less the pool fee). Returns `ShieldOutcome{txid, state}`: `Applied{balance}`, `ProofWaiting` (no InstantSend lock in its window), `NotApplied{error}` (refused before the transition was signed: nothing reached Platform) or `ConsumptionUnknown` (the apply may have executed, unproved: Platform said the lock is already consumed, or the apply failed after signing; "Checking", "This amount may already be in your shielded balance. Choose Check again to confirm it."); nothing is lost in the last three (`pending_shields`, `resume_shield`). A resume never moves a lock's funds twice: Platform takes a lock once. A `consumption_unknown` lock does not block a new shield; any other pending one is `shielded.shield_pending{txid}`. Held back as a top-up is, as Shielded still syncing: `shielded.not_synced{core}` while a running SPV is not caught up or Platform writes wait for masternode sync (`platform.context_unavailable` with SPV stopped), `shielded.not_synced{startup}` while the DashPay bring-up runs (`platform.unavailable` once it ended without Platform's answers; the call has it run again), and `shielded.not_synced{account}` until the keys are bound. A lock spends at most 50 coins: the quote refuses one whose fewest coins (largest first) are more, and the funding signer refuses a build of more than 50 inputs when key-wallet's builder shows it, before any signature (the call ends `Cancelled`, its Funding charge refunded), so nothing is tracked or sent, its coins free and the step not left pending: `shielded.too_many_inputs{inputs, max}` (combine coins first; `inputs` is then `max + 1`, at least). A funding whose outcome is unknown is `platform.broadcast_unknown{artifact}` with its step. A lock the library definitely refused to send (no peer connected) and no longer tracks, in memory or on disk, ends the call as not sent: `platform.context_unavailable`, its coins free at once and the step used again (`lease/unsent.rs`; alike for `platform_fund`, `top_up` and a registration, which waits for the network and funds again). Any other funding that fails after its lock is signed reads possibly sent: the call itself is `platform.broadcast_unknown{artifact}` with its step, its step reads `MaybeSent` (`dispatch_status`), the inputs of a lock the library stored stay held, and every later shield or `shield_mixed_coins` is `platform.broadcast_unknown{artifact}` with that step before its grant is redeemed, until Tools ▸ Repair resolves the step (`resolve_stuck_funding`; it reads `NotSent` once the self-spend is ChainLocked). The renderer's text for it names Tools ▸ Repair. **Core Max (`QuotedAll{coin_set}`, version 113, §7 item 92):** as `platform_fund(QuotedAll)`'s under the `Shield` lease, step `shield/<k>/funding` and the shield's funding key, with the pool's floor: the CoinJoin claim through the funding, the plan read again under the fence, a drain signer that signs exactly the planned build, `shielded.coins_changed` (unsigned) if the outpoints differ from the displayed quote or the build differs from the plan. The lock is a shield's: `pending_shields`, `resume_shield` and Repair treat it as any shield's. | `ShieldedError` |
| `resume_shield(txid, grant)` | async | Applies the pending shield lock `txid` (waiting up to 30 s for its proof), the outcome as `shield_from_core`'s: for a `consumption_unknown` lock this is "Check again", on the same outpoint with any proof the library derives for it, never a new lock, new funding or other coins; Platform's proof settles it, of the apply or, where that says enough, of the lock's use (§2.13 "Shield locks"), and a used lock is never signed for. One of this install's that was closed since it was listed signs nothing and says so with `used_before`: `ConsumptionUnknown` where Platform proved it partly used, also where that rest was recovered since, else `Applied` where it is settled. `invalid_argument` for any other txid that is not a pending shield of the wallet; `shielded.not_synced{account}` until the keys are bound; `shielded.not_synced{journal}` while the dispatch journal is not read (only a closing session's, §2.13) (`platform.unavailable` if it cannot be). The grant needs `max_duffs` ≥ 1 (the lock's one-time key), none of which is spent: the lock's credit key signs a new bundle, so "Check again" asks for the same confirmation as any signing action. For a payment the grant is a `ShieldPayment` of its `payment_plan`. That plan also covers every payment of this install's to the same person made since (`PendingShield.paid_since`), and every later one whose recipient this install's records no longer say (`unnamed`; one whose username is kept counts for a plain address only, one whose username was kept and can't be read any more for a username too): but none from the Dash wallet that Platform's proof says it refused (§2.14, a rest of its lock): the plan binds all the review says, each payment with its amount and time, sure to be theirs or not. Where that has changed since the plan was read, `shielded.paid_since`, which brings the review to show instead (`FinishReview`: `delivers`, `paid_since` and the `payment_plan` the next grant is of, as the status would say them had it the time), and where they can't be read, or a later send's recipient is not known before the session's first scan, `shielded.paid_since_unread{txid}`; the grant stays unused. With any made since, a grant of an open signing window is refused (`platform.needs_grant`): the user approves this one itself, with the credential where the vault has one. The check, the use of the grant and the hand-over run under the wallet's one Shielded lock, which every payment to a Shielded address holds from before its first record: none comes in between. `ShieldOutcome.used_before`: Platform had proved the lock used, in whole or in part, before anything was signed; `state` says what that showed, and the grant stays unused. | `ShieldedError` |
| `shield_mixed_quote()` | async | `MixedShieldQuote` ("Move mixed coins" to Shielded, 0.2 MIX-SHIELD): one asset lock of every coin of CoinJoin account 0 (its CoinJoin addresses' coins) but one that dust protection locked, which stays: `inputs`, their sum `total_duffs` (the `Spend` grant's `max_duffs`), the lock's `fee_duffs` bound, the lock's `duffs` (total less the fee bound, at least), Platform's `pool_fee_credits`, the `credits` the shielded balance gains, and `total_duffs` split into `fully_mixed_duffs` and `not_fully_mixed_duffs` (the confirm names both: the coins are combined on-chain). Reads coins only. The gate; `shielded.mixing_active` while the wallet mixes (stop mixing first); `shielded.nothing_to_move` for no coin; `shielded.coins_locked` for a coin the user locked or a flow holds, or one of the account the wallet cannot place on its CoinJoin address paths (the library's drain would take it too); `shielded.coins_unconfirmed{coins}` while coins are not in a block yet, or are coinbase outputs not mature yet (the move takes them all; an InstantSend lock is not enough, as for a sweep: SPV cannot see a mixing transaction's foreign unconfirmed ancestors); `shielded.too_many_inputs{inputs, max}` above 50 coins (combine coins first); `shielded.below_minimum{min}` for a lock whose credits do not clear the pool fee; `shielded.shield_pending{txid}` and `shielded.not_synced{journal}` as `shield_quote`'s. | `ShieldedError` |
| `shield_mixed_coins(grant)` | async | The quote's refusals, read again under the coin fence and the wallet's lock, then under a `ShieldDrain` lease begun from `grant` (a `Spend` grant whose `max_duffs` covers `total_duffs`, else `platform.grant_exceeded`; any other grant `platform.grant_invalid`), and the wallet's claim on its CoinJoin account, held through the funding (`shielded.move_running` while a sweep, consolidation or send again of its chunks runs, `shielded.mixing_active` while it mixes; no mixing starts meanwhile, m3 `start_mixing`), one asset lock spending every planned coin, signed by the drain scope `ShieldDrainFunding` (item 80), which signs only the planned coins, one signature each, their sum within the grant, and admits the library's build before its first signature only when its inputs are exactly the planned coins at their planned values, each still confirmed, and its one output is the lock's burn of a credit to the account's next shield address within the planned fee of the planned sum: any other build (a coin that arrived after the plan, a planned coin replaced or unconfirmed) is refused unsigned (`shielded.coins_changed`: quote again; nothing tracked or sent), and so is a credit below the library's drain minimum (`shielded.below_minimum{min}`), which the library itself would only judge after signing. The lock is a shield's (funding type `AssetLockShieldedAddressTopUp`, step `shield/<k>/funding`): applied as `shield_from_core`'s, `ShieldOutcome` with the same states, pending in `pending_shields`, resumed by `resume_shield`, and a pending one blocks a new drain (`shielded.shield_pending{txid}`). A refusal before the lease begins leaves the grant unused: the gate and the holds, the claim, the quote's refusals read again, `platform.grant_exceeded` and `platform.grant_invalid`. One after it leaves the grant redeemed, since the lease redeemed the vault grant when it began, so a new move needs a new grant: the funding permit's refusal, the drain signer's (`shielded.coins_changed`, `shielded.below_minimum`, and `shielded.too_many_inputs` past 50 inputs), and any other failure of the funding call. A refusal before any signature charges nothing against the lease's budget: the call ends `Cancelled` (or `NotSent`), nothing is signed, and its Funding charge is refunded. A failure after the drain signer signed reads possibly sent as a shield's does (`shield_from_core`), but for a definite refusal to send (the library's minimum-lock floor, which it judges only after signing, is a backstop the drain signer's check before signing reaches first): its step reads `MaybeSent`, and every later drain or shield is `platform.broadcast_unknown{artifact}` with that step, its grant unused, until Tools ▸ Repair resolves it. For a drain's step `resolve_stuck_funding` spends exactly the lock's recorded CoinJoin inputs still unspent, never pooled with other coins and signed as a CoinJoin payment, refused while the wallet mixes (`coinjoin.mixing_active`) or a move of its CoinJoin coins runs (`coinjoin.move_running`); the step reads `NotSent` once that self-spend is ChainLocked, and the next drain funds its lock on the next step. | `ShieldedError` |
| `stuck_shield_fundings()` | async | Tools ▸ Repair's listing: the wallet's shield funding steps (`shield/<k>/funding` for a deposit or drain, `shield/pay-<hash>/funding` for a payment) that read `MaybeSent` or `WillBeSent`, in step order, the steps every later shield and drain is refused for (`platform.broadcast_unknown{artifact}`, `platform.will_be_sent{artifact}`), then its Platform address fund steps (`paddr/<k>/funding`), which refuse every later `platform_fund` alike. Nothing applied or not sent is listed, nor a step whose lock was broadcast and waits for its proof or its apply, after the proof window ran out or read back after a restart (`pending_shields` lists that lock, `resume_shield` applies it). Each `StuckShieldFunding` carries `repair`: what `resolve_stuck_funding(step)` would spend now, from the same draft, estimated without signing or reserving anything (`ShieldRepairCost`: `mixed` when the step's lock drained the CoinJoin account, so the self-spend takes only the CoinJoin coins its records name; the inputs, their sum `total_duffs`, and `fee_duffs`, the self-spend's fee, which its `Spend` grant must cover), or the error that call would answer now (`stuck_funding` with its refusal, `coinjoin.mixing_active`, `coinjoin.move_running`, `invalid_argument` when no coin is left). One refusal is for the listing alone: `OwnLockUnconfirmed(txid)` (code `spend_unsettled`) where only the step's own lock is in the way, recorded by the wallet and in no block. `resolve_stuck_funding` then signs and pays nothing: it abandons that lock and answers `lock_abandoned`; its coins come back after a rescan, and the step has a price again. The app offers that as stopping the payment, under a grant too small for any fee. The app's listing passes on only a reason that names no transaction, coin or address, and whether it may clear by itself (dw-app `ShieldRepairBlocked`), never the error: `resolve_stuck_funding` answers the details. Reads the dispatch journal and the wallet's coins only; `platform.unavailable` until the journal and the tracked rows are read. | `ShieldedError` |
| `shielded_send_quote(to, credits)` | async | `ShieldedSpendQuote`: `credits`, Platform's `fee_credits` for the transfer, `total_credits` and the `grant` (`max_credits` = total). While `spends_available` is false `platform.unavailable` first, before any read (§7 item 111). The gate; `shielded.invalid_address{detail}` for `to` that is not a shielded address of the network; `shielded.not_synced{account}` until the account is established; `shielded.below_minimum{min}` for 0; `shielded.insufficient_funds{needed, available}` above the spendable balance; `shielded.too_many_notes{notes, max, most}` when the notes the library would select (largest first) are more than one transition carries at the protocol version (#550): `max` is the most notes whose spend of this kind fits `max_state_transition_size` and `max_shielded_transition_actions`, from dpp's own wire form with every variable field at its largest (6 at protocols 14 and 15; 7 measured over the limit on testnet, dashpay/platform#5573), and `most` the most one spend of this kind moves (the largest `max` notes or fewer, less their fee), in credits. The spend quotes again under its hold, so this refusal comes before the grant is redeemed or any note reserved. | `ShieldedError` |
| `shielded_send(to, credits, memo, grant, options, progress_id)` | async | `grant` is the one issued for this payment (`bind_platform_grant`: `to` and `credits`), else `platform.grant_invalid`, unused, once spends are on. Before the grant is used, as for `shield_payment`: an earlier payment of the Dash wallet to the same person whose result is not known refuses with `shielded.earlier_open{txid}` (unless it is `Warn` and named in `accept_earlier`), `shielded.earlier_unconfirmed{txid}`, `shielded.earlier_unchecked{txid}`, or with `shielded.earlier_arrived{txid}` when it arrived after the user had been told that its result is open or not confirmed, had said that it had not or had been warned of it (`accept_earlier`), whoever found that, until `answer_earlier_payment` is called for it with `arrived: true`, once the user saw that. That the user was warned of those in `accept_earlier` is noted before the look (an error where that fails), and taken away once the new payment is known to have gone (only "not confirmed" or a Finish that failed or has no result notes one of those again), or the user finished them. `shield_payment` also waits (`shielded.spend_pending`) for an open payment from the Shielded balance once one was answered for. `ShieldedSendOptions` names `confirm_unrecorded`, `tip` (`ShieldPayee`: the username whose published address `to` is; `invalid_argument` for an invalid one) and `invoice`. With an `invoice` (`ShieldedInvoice{key, deadline}`, a gift card order) the dispatch hook binds the invoice to the transition's hash, durably and before the spend's artifact, and refuses the send (`shielded.spend_refused`) after `deadline` or while the invoice has a payment; `NetworkSession::invoice_payment` then answers that hash until the journal reads the transition not executed. For a tip, refuse with `shielded.tip_pending` while any Shielded account of the wallet has an unresolved spend, even with confirmation. The recovery journal does not store recipients. The payee is display only: the dispatch hook keeps it sealed beside the send's activity, and the history row names it (`contact`) while private details may show. A memo is written in the library's `ShieldedMemo` layout (a 4-byte kind, then 32 bytes of text). Shielded → Shielded: `invalid_argument` for a memo over 32 bytes and `shielded.invalid_address`, then `shielded.not_synced{journal}` while the dispatch journal is not read (only a closing session's, §2.13) (`platform.unavailable` if it cannot be) and `shielded.unrecorded_spend` while the wallet holds an unrecorded spend and `confirm_unrecorded` is false (DEC-1057, above), then the quote's refusals, then under the `ShieldedSpend` lease, quoted again once no sync pass can move the notes and charged that total (a fee above what the grant confirmed is `platform.grant_exceeded`, nothing signed), the library's transfer from account 0's notes to `to` (change to the account's own address), proved, accepted by the dispatch hook and broadcast, waiting for Platform's proved result. `platform.unavailable` while the hook is not set, before the grant is redeemed; `shielded.spend_refused` when the spend was refused before anything was sent (§2.13 "The dispatch hook"). Returns `ShieldedSpendOutcome{credits, balance, to, state, unresolved, pending_reason}`: `state` `done`, or `pending` for a broadcast with no proved answer ("Unconfirmed spends" above; no retry) and for a send that failed after the library stored it (`unresolved` names the retained armed transition, or is `null` when only an unresolved disposition holds the notes; `pending_reason` carries a known broadcast refusal while the hold stays in place, or `null`; "The dispatch hook"). | `ShieldedError` |
| `unshield_quote(credits, to)` | async | As `shielded_send_quote` for a withdrawal to Core: `to` a P2PKH or P2SH address of the network, or the wallet's next receive address when `None` (`shielded.invalid_address` otherwise), plus `expected_duffs`, what reaches the address. | `ShieldedError` |
| `unshield_to_core(credits, to, grant, confirm_unrecorded, purpose, progress_id)` | async | For a `to` that is not the wallet's own, `grant` is the one issued for this payment (`bind_platform_grant`: `to` and `credits`), else `platform.grant_invalid`, unused, once spends are on. Its own takes one issued for this payment or for none. With no `to`, and for every other move inside the wallet or of tokens, a grant issued for a payment is refused the same way. Shielded → Core: the journal and `confirm_unrecorded` gates as `shielded_send`'s, then the quote's refusals, then under the `ShieldedSpend` lease the library's `withdraw` to `to` at Core fee rate 1, as `shielded_send` otherwise. With `purpose` `Payment`, `platform.sync_not_ready` before the grant is redeemed while the sync is not running (§7 item 117). The duffs arrive when Platform's asset unlock is mined. Platform refuses a withdrawal from a pool holding fewer than its minimum of notes (250 in every version at the pin, `minimum_pool_notes_for_outgoing`); when nothing is held that refusal is `shielded.pool_too_small{notes, required}` ("Shielded withdrawals open once the network's shielded pool has enough activity. Try again later."). When the library keeps the signed spend or its notes held after a pool-floor refusal, the call returns `state: pending` with `pending_reason: PoolTooSmall { notes, required }` while the hold stays in place until verified reads settle it. The engine does not check the floor first: mainnet and testnet are past it. | `ShieldedError` |
| `unshield_to_platform_quote(credits, to)` | async | On every network mainnet included, since its funds review (§7 item 99). While `spends_available` is false, `platform.unavailable` (§7 item 111). As `shielded_send_quote` for an unshield to one of the wallet's own Platform addresses (C-routes D-C1, C1b): `to` a Platform address of the network (bech32m, `shielded.invalid_address` otherwise) in the wallet's Platform payment account (`shielded.invalid_address{detail: "not this wallet's Platform address"}` otherwise), or its receive address (`platform_receive_address`'s) when `None`. Platform's fee for an unshield (the transfer's plus the flat cost of the address's credit, `compute_shielded_unshield_fee`); `credits` above 0 (`shielded.below_minimum{min: 1}`) and at most `i64::MAX`; `expected_duffs` is `None`. | `ShieldedError` |
| `unshield_to_platform(credits, to, grant, confirm_unrecorded, progress_id, top_up)` | async | On every network mainnet included, since its funds review (§7 item 99). `top_up` (`TopUpIntent{identity, credits}`) is the identity top-up this is the first step of: the move's `FromShielded` row carries it, stored before the send, so a restart between the steps finds the move (#2701). Shielded → Platform: the hook, journal and `confirm_unrecorded` gates as `unshield_to_core`'s, then the own-address rule above (before the quote and the grant: a refusal keeps the grant), then the quote's refusals, then under the `ShieldedSpend` lease the library's keyset unshield (`shielded_unshield_to_with_keyset` with the keyset the vault derives: the seed never leaves the vault, and the call never uses the seed-taking `shielded_unshield_to`) to that address, as `unshield_to_core` otherwise: the same pending outcomes (including `pending_reason: PoolTooSmall { notes, required }` when a pool-floor refusal stays held), `platform.broadcast_unknown{artifact: "shielded unshield"}` and `shielded.pool_too_small{notes, required}` when free. It takes the shielded wallet lock and no Platform-address lock: it spends no address nonce, so a held move does not refuse it. The outcome's `to` is the address paid, bech32m. The dispatch artifact's kind is `unshield`. Returns `UnshieldToPlatformOutcome{credits, balance, to, state, unresolved, pending_reason, record}`: `ShieldedSpendOutcome`'s fields, plus `record`, the `platform_activity` row id of the spend's `FromShielded` record when the hook armed one (version 79); a host offers a next step on those credits only once the outcome or that row is `Done`. **Disclosed limit (#551, two copies of the wallet):** the proof that settles the unshield checks the spent nullifiers and the destination's balance at the proof height, not a credit of this transition (dashpay/platform#5243). A competing spend of the same notes from another install with the same recovery phrase can satisfy it, so the `FromShielded` record can read `Done` although this unshield credited nothing, and the allowance it leaves on that address can hide the next incoming payment to it from `platform_activity`. Balances stay correct (both are proved reads). This is the limit #1602 accepted for `unshield_to_core`. | `ShieldedError` |
| `shielded_move_quote(to, credits)` | async | §7 item 116. A move of `credits` from Shielded to the wallet's own Dash wallet (`ShieldedMoveTo::Core`, a withdrawal to a fresh receive address) or Platform receive address (`Platform`, an unshield), in as many transitions as its notes take, at most `MAX_TRANSITIONS` (24), or `MAX_TRANSITIONS_OWN_KEY` (5) while a payment would be signed by a lease holding its own key (§7 item 116): `unshield_quote`'s or `unshield_to_platform_quote`'s gates and per-transition range, then the plan over every account the library spends from (account 0, then each identity's tip account): an amount one transition of some account carries is one transition of the first such account, as the ordinary spend picks; a larger one the fewest transitions that reach it, each of one account's notes, account 0's first, largest notes first, each transition but the last spending its notes whole, each at most one withdrawal's limit (`Rules::max`) for Core. A note that alone moves more than that limit is one transition of the limit that leaves change, which only a plan's last transition may: at most one such transition counts, laid out last, and its account's other notes and the change wait for a later move (the library selects that note first for any transition of its account). The quote is the plan's totals: `credits`, `fee_credits` the sum of every transition's fee, `total_credits`, the grant of both, for Core `expected_duffs` summed over the transitions, and `transitions` how many it takes (every other quote of a shielded spend says 1). A plan of one transition is that transition's ordinary quote. Above the most the plan moves (Max): `shielded.too_many_notes{notes, max, most}` with `most` that Max, which quotes ("move up to … first, then the rest"), when more moves would move it; else `shielded.insufficient_funds{needed, available}` with `available - (needed - credits)` the most every note moves in any number of moves, with no ceiling and no withdrawal limit. An amount that would leave its last transition under the withdrawal minimum (within the minimum, about 1,190 duffs, above where one transition's notes end) is `shielded.below_minimum` with `CreditRange{min, max}`: `max` the most under it that moves, in whole duffs; a move to Platform never is (its minimum is a credit). | `ShieldedError` |
| `shielded_most(kind)` | async | §7 item 116. `ShieldedMost{one, one_every, whole, whole_every, rest, spendable}`: the most a spend of `kind` (`Send`, `Core`, `Platform`) moves out of Shielded now, fee out, in one transition and (Core, Platform) in a move of up to the ceiling a payment authorised now would have (`MAX_TRANSITIONS`, or `MAX_TRANSITIONS_OWN_KEY` on a lease's own key); each `…_every` says it takes every spendable note of every account. Each transition spends one account's notes; `whole` is the most the ceiling's transitions move across every account. A transition that would move less than the minimum (the withdrawal minimum, or a credit to Platform) and a duff is left out, so `whole` in whole duffs always plans. `rest` (Core, Platform; 0 for `Send`) is what later moves would move after `whole`: what transitions of every note move with no ceiling, less `whole`, never more (a note over one withdrawal's limit counts that limit, its change none); 0 when `whole` takes every note that moves (notes worth less than their fee move in no move). | `ShieldedError` |
| `shielded_move(to, credits, grant, confirm_unrecorded, progress_id, what)` | async | §7 item 116. The move `shielded_move_quote` quoted. `what` (`MoveFor`): `Own`, the user's own, with what its review showed (`ReviewedMove{total_credits, expected_duffs, transitions}`): under the spend's own hold a move that comes to another total, payout or number of transitions by now, more or less, in one transition or several, is `shielded.coins_changed`, its grant kept and nothing recorded; `Payment`, which to the Dash wallet starts only while the sync runs (item 117), before the grant is redeemed and before anything of the move is written; or `Purchase(PurchaseIntent{provider, order, duffs})`, a payment too, the gift card order a move to Core is made for: the dispatch hook links each of its withdrawals to it (`shielded-purchase:<order hash>:<activity id>` in the wallet's local scope: the order and price, the address, amount and time of the withdrawal, and the height the chain was settled to by then, the lower of the wallet's scan and the best ChainLock) before the withdrawal's artifact, and refuses a send whose link it cannot write; `purchase_moves` reads the links (#2688). A move of several transitions also keeps it in a row of its own, all in the key (`shielded-move-purchase:<order hash>:<duffs>:<move id>`), written with the move's record and removed with it: an app from before it that finishes the move rewrites the record and leaves the row. A `Purchase` with no seller, order or amount, or of a move to Platform, is `invalid_argument`. A plan of one transition is `unshield_to_core(credits, None, …)` or `unshield_to_platform(credits, None, …)`, unchanged. A larger one, under the shielded wallet lock: `confirm_unrecorded` as theirs, the plan again, `platform.grant_exceeded` (grant kept, nothing reserved) when the grant does not cover its total, then a durable `shielded-move:<id>` record written under the first transition's hold before its hand-off, and the transitions in order under one `ShieldedSpend` lease from `grant`. Each transition's quote, check and send read the account its record names and no other: one that account cannot pay is refused before the grant is read. Each signs only when the selection under its hold is exactly the record's notes, amount and fee (else `shielded.coins_changed`, nothing signed). The first transition's refusal is the call's error; the record written before its hand-off is kept dismissed (`stopped`, no Finish) until pruned. That record notes its opening transition in flight until the transition's outcome is noted, so one refused whose outcome could not be written reads `stopped` the same way. A later refusal ends the call with the move `unfinished` (its notes free) or `stopped`. Returns `ShieldedMoveOutcome{view, balance, stopped, unresolved, pending_reason, record}`. | `ShieldedError` |
| `shielded_move_finish(id, grant, progress_id)` | async | §7 item 116. Runs the rest of the `unfinished` move `id`: `shielded.invalid_address` (grant kept, nothing signed) when the record's address is not the wallet's own, and the move stops only for an address that is never the wallet's; one not resolved yet waits (`resolving`); `platform.grant_exceeded` (grant kept) when `grant` does not cover its `remaining_credits`; only the record's transitions, each as reviewed. A move not `unfinished` is read, nothing run; an unreadable record (another version, no tag, out of bounds, or a tag that once failed) is `invalid_argument` before the grant is read; a record whose tag does not verify under the lease the grant begins is `invalid_argument` before its first transition, nothing signed, and reads `unreadable` from then on (§7 item 116). | `ShieldedError` |
| `cancel_move_check(progress_id)` | sync | Ends the move between the wallet's own balances that `progress_id` names (`shielded_move`, `shield_from_core`, `platform_fund`, `move_to_core`, `platform_shield`, `unshield_to_platform`) while it is still checked against the wallet as it is now, before its grant is redeemed: `true` when nothing of it was signed and nothing will be. Its own call then ends `platform.cancelled`, the grant kept. `false` once the grant is redeemed, and where no such move runs; `MoveProgress.can_cancel` says when that is, whatever the stage. An unknown or removed wallet is `wallet_not_found`. The check of one the user just approved for the wallet's own balances (not a payment's move, nor a finish) ends the same way by itself after 60 s, on the clock that counts sleep (`boot_clock`), and the step that redeems the grant decides: cancelled, late or spent. The time this device works on a proof is not counted, the time the app stood still is, in a proof too. A clock that can't be read ends the check. A `progress_id` that names a move that still runs is `invalid_argument` for another. | `ShieldedError` |
| `shielded_move_dismiss(id)` | async | §7 item 116. No transition of the move runs again; one the library holds still finishes; what is left stays in Shielded. An unreadable record is left as it is and no longer listed. | `ShieldedError` |
| `stop_purchase_moves(provider, order)` | async | (#2688) Gives up the rest of every move made for a gift card order (`shielded_move`'s `purchase`), as `shielded_move_dismiss` does for one, under the shielded wallet lock (it waits for a move or finish that runs). A host asks it, then reads `purchase_moves` again, before a payment of the order moves anything: a move cut off between its transitions is otherwise finished on its own too. | `ShieldedError` |
| `shielded_moves()` | async | §7 item 116. The wallet's move records, oldest first, each as a `ShieldedMoveView` derived from its notes now (one whose address is not the wallet's reads `stopped`; an unfinished one's `can_finish` says whether its next transition would sign now, false while a note received since takes its notes' place or while its address waits to resolve; `resolving` says it waits for its address to be the wallet's again, which a sync resolves), then the unreadable ones (another version, no tag or one that failed, out of bounds) as `unreadable`. A snapshot: a listing never waits for the shielded wallet lock. One that finds it free settles, holding it from its first read of the records to its last read of the notes and letting it go before it reads the network (the protocol version); one that finds it held settles nothing, and reads a handed-off transition whose notes read free as `pending` only while a move or a finish of the wallet runs. A caller whose Finish then answers busy or refused reads the moves again. | `ShieldedError` |
| `shielded_history(offset, limit)` | async | The account's activity rows (`ShieldedActivity`), pending first, then by block height, newest first: kind, direction, credits, fee, counterparty (a shielded, Platform or Core address), memo, block height, status, when this device recorded it, and `contact`: the DashPay contact a withdrawal paid (item 101), or the username a send paid. `paid_from_core` marks a payment the Dash wallet made to someone else's shielded address when this install wrote its dispatch mark as it made the payment (read only); a payment whose mark this install did not write (no single row matched, the app stopped first, a restored wallet or another install of the seed) reads as an ordinary send. `limit` above 500 is `invalid_argument`. Since version 119 it restores a missing pending row for a local dispatch the store still holds and reads it as a held refusal. The refusal lookup uses the displayed activity IDs, and archived artifacts do not participate in row reconstruction. The gate. | `ShieldedError` |

The desktop's Mixed pool uses the M3 `coinjoin_status` pool balance. A move quote still determines
which coins can move into Shielded and which fee applies. The displayed pool can also include
coins being mixed and denominations on restored ordinary accounts.

**Restart protection (version 119).** The dispatch journal holds the selected nullifiers of a local
spend before its first broadcast. Executed spends and notes proved spent stay excluded if a rescan
after restart has yet to see their nullifiers. Open dispatches also hold their selected notes until
the library can settle them. An unreadable hold refuses the spend. An imported 0.1 spend whose inputs
are gone without evidence of its own transition reads as unknown.
An open dispatch the library no longer tracks (an orphan) is released only when a proved read shows
its anchor pruned above the anchor height recorded for it, in a pass whose scan reads every one of
its unspent inputs unspent. That height comes only from a verified read that found the anchor recorded, at
dispatch or on a later pass, and is kept durably per transition: a trusted-fallback anchor read, or a
tree size from a later open, never supplies it, so an orphan without one stays held, across restarts,
until such a read records it (and for good if its anchor is pruned first). An orphan with some inputs
already marked spent is judged on its unspent inputs alone: the release frees those and keeps the
spent marks; one with every input spent is never released.

### 2.14 Unfinished transfers (`unfinished.rs`; 0.2 RECOVERY)

Funding asset locks whose credit output pays one of the wallet's funding keys and whose Platform side is not known to
have happened: Core → Shielded locks (funding type `AssetLockShieldedAddressTopUp`, 5) and, since version 56, Core →
Platform address locks (type 4, `AssetLockAddressTopUp`, "Add from Dash wallet", applied as `platform_fund` applies them). The restore scan matches a credit output's script to the wallet's funding
pools only, so a third party's lock paying one of those keys is listed too (finishing it credits the wallet). A lock is
listed while the library tracks it (`list_tracked_locks`) and it is neither the library's proved `Consumed` nor recorded
settled. It is **this device's** (`origin: thisDevice`) when one of the kind's funding steps signed it (the journal's
`signed_lock` rows) and it is alone in its transaction, else **restored** (`restored`): an earlier install's or another
device's of the same seed, which platform-wallet's restore scan rebuilt from the chain (`RecoveredFromChain`, with its
ChainLock proof), or which the wallet saw as the other device made it (`InstantSendLocked`, with its InstantSend proof). 0.1's `pending_shields` lists this device's shield locks too, so a host shows this device's from
there and the restored ones from here (it filters by `origin`; the Home card shows `restored` only).

**Evidence by outpoint.** One lock transaction can carry several credit outputs, of one funding type or of several,
each a lock of its own. Every record a finish writes is by outpoint, in the wallet's local scope of `app.sqlite`
(`recovery.<kind>.settled.<txid>:<vout>`, `recovery.<kind>.unknown.<txid>:<vout>`), kept across restarts. 0.1's records
by txid (the journal's `top_up_settled`, `shielded.shield_unknown.<txid>`) are still written for a lock alone in its
transaction, so 0.1's pending shields agree, and are read for a lock only when its transaction's payload has no other
credit output (a txid record of a top-up output never hides a shield output of the same transaction).

For these funding types nothing the wallet can read says whether Platform already took a lock (no query of spent
outpoints; the library keeps a restored lock "consumption unknown"). A lock is unfinished until an apply is tried, and
trying is safe: Platform executes at most one apply of an outpoint (rs-drive-abci
`common/asset_lock/proof/verify_is_not_spent`). Only Platform's proved execution finishes a lock. Its "already
consumed" for the exact outpoint (`PlatformWalletError::AssetLockAlreadyConsumed`, the library's typed
`IdentityAssetLockTransactionOutPointAlreadyConsumedError` matched to the outpoint) is unauthenticated and settles
nothing; neither does any failure after the lock's credit key signed, whatever the kind's apply returns. A failure leaves
the lock `checking`, and so does the answer for this device's own shield lock (as its pending shield). A type-4 lock, or a
restored type-5 one, takes the answer as finished elsewhere (`reportedUsed`, below). The pinned storage attests
asset-lock reconciliation (atomic changesets and tracked asset locks, platform-wallet-storage `persister.rs:1341-1373`;
`WALLET_RESTORE` is no longer needed), so the library records the answer itself when a ChainLock proof is at hand
(otherwise it records nothing): `mark_asset_lock_consumption_unknown` (`sync/tracking.rs:352-424`) moves the row to
`RecoveredFromChain` with the outpoint's ChainLock proof. Either way the call returns `AssetLockAlreadyConsumed`. At a backend that does not attest it, the library refuses with
`PlatformWalletError::Persistence` "asset-lock reconciliation requires persistence capabilities …" instead, and only
after matching the answer to the applied outpoint (`asset_lock/orchestration.rs:345-411`), so the engine reads that
refusal, and no other persistence error, as the answer for that outpoint. Balances come only from proved reads.

**States** (`UnfinishedState`). `confirming`: the library's row holds no proof, whatever its status (a restore files
another device's lock still in flight as `InstantSendLocked` with none; a `RecoveredFromChain` row without one reads
`confirming` too). `ready`: a lock of this device's, proved, and not tried or refused
before its signature, or a restored one Platform's proved state recently showed unused. `checking`: the apply may have
executed, unproved (recorded by outpoint, kept across restarts), a restored lock no recent proved read showed unused,
whatever its proof, or a lock of this device's the library recovered from the chain, whatever its value. `unsupported`: can't be finished in this version, a
credit output other than its transaction's first (`vout` ≠ 0): at the pinned platform-wallet the apply re-derives the
credit key of the payload's first output (`sync/recovery.rs:1848`), so the narrowed signer would refuse it; never
offered a finish. `tooSmall`: worth less than the Platform fee its apply pays (for a shield, the pool fee of 0.1's
shield quote, at the version the SDK holds), so the apply would leave nothing and refuses it with the kind's code
(`shielded.below_minimum` for a shield); never offered a finish.
`recoverable` (version 95, #402): a type-5 lock Platform proved partly used, a shield it refused after charging a
penalty. After any signed shield apply Platform does not prove, the engine reads Platform's proved state of the outpoint
(`SpentAssetLockTransactions`); an item holding an `AssetLockValue` is partly used, and its `remaining_credit_value` is
kept by outpoint (`recovery.shield.remaining.<outpoint>`). Such a lock lists `recoverable` with
`remaining_credits`, when they are at least Platform's fee for moving them (an address funding of no input and one
output at the version the SDK holds), else `tooSmall` with `remaining_credits`; it is never `checking`, and a finish of
it is `notApplied{error: "recovery.partly_used"}` before the lease (a shield apply would fail every time). Only
`recover_transfer` moves it. An unreadable remainder excludes the Shielded kind from the list and refuses a finish. An old zero
remainder reads as used up. Platform Activity completes an armed recovery of that exact outpoint with its estimate.
A restored shield gets a proved spent read before its finish. It remains Checking if that read is unavailable.
A proved used-up read records the lock used elsewhere only when no recovery record exists for it or the record is not
this wallet's armed recover of that exact outpoint; a record that cannot be read is a storage error, with nothing
recorded and the grant kept, and the next read decides.
`reportedUsed`: never listed in this version: a lock Platform reported already used leaves the
list (below). `LockFinish::reportedUsed`: a type-4 lock, or a restored type-5 one, Platform answered "already consumed" for, by its exact
outpoint (unproved): taken as finished elsewhere, it leaves the list and the card, and every later finish of it reads
`reportedUsed` with no apply (§7 item 79). `notActive`: the kind is not active on the network, by the protocol version the SDK holds (the list makes
no Platform query and binds nothing; until a proved read raises it, that is the version the session starts at: 15 on mainnet and testnet, the library's floor, 14, on a devnet or regtest).

**Finishing** (`LockFinish`). Under the kind's per-wallet lock (a shield's, so a finish and a shield never interleave),
the lock is read again: one finished meanwhile is `applied` with no apply. Before any lease is begun, so the grant is
kept: a lock with no proof is `proofWaiting`; an `unsupported` one is `notApplied{error: "recovery.unsupported_output"}` (its own code, not the binding's "no such
command" `platform.not_implemented`; version 54); a
`tooSmall` one, or a `checking` one worth less than that minimum, is `notApplied{error}` with the kind's code
(`shielded.below_minimum`); a kind that is not active or not ready is
`notApplied{error}` with the refusal's code alone (`shielded.not_active`, `shielded.not_synced`; the host asks
`shielded_status` for the detail); and a grant with no `max_duffs` is refused
(`platform.needs_grant`) unredeemed. Otherwise, under a lease of the kind's flow (`Shield` for type 5) begun from `grant`
or named by it, one call permit and the lease's funding signer narrowed to the lock's credit key (the script of the lock
payload's `credit_outputs[vout]`; any other key's signature is refused) sign the kind's `FromExistingAssetLock` of the
same outpoint: never a new lock, new funding or other coins, and no wait for a missing proof (the library's bounded
InstantSend → ChainLock fallback, 300 s for a shield, still runs when Platform refuses the InstantSend proof). The grant
needs `max_duffs` ≥ 1 (the lock's one-time key), none of which is spent. A refusal inside the apply before its
signature (the library's own checks, the prover, a call permit refused) comes after the lease, so the grant it redeemed
is spent; it moves nothing and debits no budget. The call permit counts the narrowed signer's signatures and none is
signed once it ended. Only a proved apply ends the call `Sent`; any other result (an error, the library's unproved
answer or Platform's "already consumed") ends it `MaybeSent` after a signature and `Cancelled` without one (the
lease's call records, which its lock report reads). The result: `applied` (proved; the lock is recorded settled, and a
shield's note is the library's once a pass finds it), `reportedUsed` (a type-4 lock Platform answered "already
consumed" for its exact outpoint: not settled, it leaves the lists; a shield so answered reads `checking`),
`checking` (above), or `notApplied{error}` (refused before the signature: nothing reached Platform). Repair's "Finish transfers" (`finish_asset_locks`, §2.2) runs the same finish
over eligible `ready` locks, under its own lease. For Shielded it only applies this device's known self-deposits.
Payment-bound locks are excluded from both generic finish calls; Resume requires a single-use `ShieldPayment`
grant bound to the recorded recipient, network, wallet, funding txid and amount. An unavailable binding blocks
that payment, not other status reads. A restored Shielded lock with no local dispatch evidence requires explicit
confirmation to deposit to this wallet and a separate `ShieldPayment` grant bound to its outpoint.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `unfinished_transfers()` | async | `UnfinishedTransfers{locks, complete, unread, checking}`: the wallet's unfinished locks by txid, then output, each `UnfinishedLock{txid, vout, kind, duffs, origin, state}` (`duffs`: the credit output's value). `complete` is false while SPV or the wallet's bring-up (with it a restore's scan) have not caught up: a restored lock may still be missing. Reads local state only. Once a kind has caught up and is active, a restored lock that reads `checking` only because nothing shows whether Platform took it starts the kind's background check (`checking` is true while it runs): one proved read of Platform's spent asset-lock tree per lock, one at a time, with no lock held, no lease and no signature (the read a restored lock's finish makes first); what it showed is kept under the kind's wallet lock, if the lock is still due there. Proved used up: kept as used (by outpoint, durably), so the lock leaves the list and is not read again. Proved partly used: its remainder kept (`recoverable`/`tooSmall`). Proved unused: `ready`, read again after 30 seconds, then after twice the last wait, at most 10 minutes, and at once when the balance the kind pays into moved, until it is used or finished (the device that made it may be about to use it); a read again with no proved answer takes nothing back, so it stays `ready` until 11 minutes after that proof was asked for, sleep included, or until that balance moves; a type-5 finish still reads Platform before it applies, and Platform refuses a type-4 apply of a lock it already used. No proved answer, or an answer the kind does not keep (a partly used type-4 lock; a used type-4 lock with an activity record an earlier finish armed): it stays `checking`, not read again for 10 minutes; `finish_transfer` is its Check again. After 3 reads in a row with no proved answer the check ends and every lock still due stays `checking`. A lock whose apply on this install may have executed, and this device's own locks, are never read by it. Each kind is read on its own side (Shielded through the shielded pool, type 4 through the Platform address side, version 56): a kind that can't be read (its side not open, the dispatch journal unread) is named in `unread` and none of its locks is listed, while the other kinds' are; the host says that kind couldn't be checked. With no kind read, the first kind's refusal: `platform.unavailable` while the dispatch journal is not read (own and restored cannot be told apart; it clears once the session reads it); `wallet_not_found` for a wallet the session does not hold. | `PlatformError` |
| `recover_transfer_quote(txid, vout)` | async | Version 95 (#402). What a recover of the partly used type-5 lock at `txid`:`vout` would move: `RecoverQuote::ready{credits, fee_credits}` (at least the fee; the recover's grant carries exactly `credits` as its `max_credits`), `tooSmall{credits, fee_credits}`, `finished` (recovered, or Platform proved it used up: it leaves the list), or `notApplied{error}`. **Off on mainnet** (`shielded_remainder_recover`): there `notApplied{error: "platform.feature_off"}` before any Platform read, lock, record or grant. Then the shield flow's network gate, at the version the SDK holds and then after one proved read (`shielded.not_active`), then the fund's (`platform.feature_off`), before anything else is read; under the shield and fund locks, a lock not listed `recoverable` or `tooSmall` with `remaining_credits` is `notApplied{error: "recovery.not_recoverable"}`; otherwise one proved read of the outpoint: a remaining value (which replaces the kept one), used up, or no proved answer (`platform.unavailable`). A proved used-up read is recorded as a recover's is (settled when this wallet's armed recover executed, else used); a quote signs nothing. `invalid_argument` for a txid that is not hex or no tracked type-5 lock; `wallet_not_found`. | `PlatformError` |
| `recover_transfer(txid, vout, grant)` | async | Version 95 (#402). Moves what is left on the partly used type-5 lock at `txid`:`vout` to the wallet's own Platform receive address, its only destination: the library's `fund_from_shielded_remainder_asset_lock` (`AllOwned`, no address input, the receive address as the one remainder output), never a new lock. Off on mainnet as the quote is, refused first. The quote's gates and proved read come first, under the same locks; a remaining value below the fee is `notApplied{error: "credits.below_minimum"}`. Then a `PlatformAddressFund` lease redeemed from the vault grant `grant`, refused unredeemed when it names a held lease (`platform.grant_invalid`), has no `max_duffs` (`platform.needs_grant`) or a `max_credits` other than the read's credits (`platform.grant_invalid`). One call permit and the lease's funding signer narrowed to the lock's credit key (its vault scope, `PlatformFunding`, admits the shielded top-up credit key) sign it; just before the first signature a `Recovered` activity row (§2.12 `platform_activity`) is armed, as a fund's is. It retains the exact remaining credits and refreshes the estimate when a retry signs. A retry pays the recorded destination and keeps its earlier claims. An unreadable recovery record or invalid recorded destination refuses before the grant is redeemed. `LockFinish::applied` (proved: recorded settled as the shield kind records it, the library's row `Consumed`, the row `Done` with the address's proved gain or the estimate), `checking` (a failure after the signature: still listed; the next recover's proved read settles it when Platform shows it used up, the armed row completing with its estimate), `reportedUsed` (used up by no recover of this wallet's), or `notApplied{error}`. | `PlatformError` |
| `finish_transfer(kind, txid, vout, grant)` | async | Finishes the unfinished lock of `kind` at `txid`:`vout`, as above. `invalid_argument` for a txid that is not hex or an outpoint no tracked lock of `kind` has; a type-4 lock is applied as `platform_fund` applies it (§2.12), to the address its activity record names, else the receive address, under a `PlatformAddressFund` lease of `grant` (`max_duffs` ≥ 1, none spent; one without a funding budget is refused before it is redeemed); `platform.unavailable` while the dispatch journal is not read or the lock's transaction is not tracked; the lease's refusals (`platform.grant_invalid` for a lease of another flow). | `PlatformError` |

### 2.15 App Connect sign-ins (`app_connect.rs`; 1.0 F24, dips#181)

An app's `dashpay://connect` request (dw-uri `connect`, parsed by the host; the request never crosses IPC from the
renderer, dw-app keeps it by link id) asks for keys of the user's identity bound to the app's contracts, each with a
credit budget and an expiry, and for a shared encryption key on the app's contract. The sheet and the quote read Platform
only and derive and sign nothing. An approval runs under a vault `AppConnect{max_credits, request, plan}` grant (dw-vault;
it needs a fresh credential, never a cached unlock): `request` is `hash160(appEphPub)`, `plan` the digest of everything
the quote read (the request body, the identity, the selection, the terms, each key's budget, the app's owner, every
group's owner, admins and members, what is done for each encryption binding). The approval reads it all again and
refuses `connect.plan_changed` with the grant unused when the digest differs. Its lease (`FlowKind::AppConnect`, never
a host's: `begin_flow` refuses it `platform.grant_invalid`) carries a `PlatformIdentity` signer and an `AppConnect`
signer bound to the request: the session keys' paths are built in the vault from the request's ephemeral key. Session
keys are AUTHENTICATION, `ECDSA_HASH160`, the binding's level (CRITICAL on a contract group only, else HIGH), bound as
the binding is, V1 with the budget and the expiry: never TRANSFER or MASTER, never unbound. A derived session key
already on the identity is reused only when equal, else `connect.failed{key_conflict}`. The MASTER-signed
IdentityUpdate adds them with a new encryption key's proof of possession, and disables the session keys of the same
connection id's previous grant, including a confirmed legacy grant whose recorded key IDs and expiry match Platform. Every added key must show on Platform (three reads, 2 s then 4 s apart) before the
vault seals the keys to the app (ECDH, HKDF-SHA256, AES-256-GCM, the DIP's AAD) and an unbound HIGH or CRITICAL key with
no limits signs the `loginKeyResponse`. The groups are compared again before the update and before the response. A
record (`appconnect.grants`, local scope: public keys and ids only) is written before the update. App Connect runs on
every network: mainnet, testnet, devnet and regtest.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `app_connect_sheet(link)` | async | `ConnectSheet{request, app_id, label, app_owner, identities, bindings, encryption, terms, max_funding_limit, max_expires_at_ms, earlier_approval, block_time_ms, groups}`: the request's hash, the app and its owner, the wallet's identities with a username (the hinted one alone), each binding's level, scope (a group's owner, admins, contracts, document types and tokens as proved now; a contract's `tokens`: it has tokens or is not read-only, so an update could add them) and `token_cost` (whether document writes in scope can charge tokens across `create`, `replace`, `delete`, `transfer`, `update_price`, `purchase` and any schema `tokenCost` entries: `none` when proved absent and immutable for the scope, `known{charges, mutable}` naming each token and its maximum per-action amount when resolved from fetched contracts, or `unknown` fail-safe on fetch/parse failure, unfetched external token, mutable whole-contract without current costs, or a group), the default terms (the app's total ask capped at `max_funding_limit`, 5 DASH, its earliest expiry kept between a day and a year), `max_funding_limit`, the most an approval may set, `max_expires_at_ms`, the latest expiry an approval may set (`block_time_ms` plus 365 days), and `earlier_approval`: the choice of this wallet's last approval of the request when Platform holds no response to it, so its keys may be on the identity; approving that choice again reuses them, where the sheet's default terms (its expiry moves with the block time) would conflict with them (one with a response refuses the sheet, `connect.answered`), and `groups`, the digest of the group facts the bindings show. `label` is the app's claim. Refused before any read: another network (`connect.network`), an encryption binding off the app's contract (`connect.unsupported`); after the reads: protocol below 14 (`connect.protocol`), a missing contract, document type or group, a system contract as the app's, a contract that did not opt in to encryption (`connect.invalid`), a group or contract of another owner (`connect.owner`), a group over 200 members (`connect.unsupported`), no identity with a username (`connect.no_identity`), a hint the wallet does not hold (`connect.hint`), a request more than 10 minutes old by either the wallet clock or the proved block time, or more than 2 minutes ahead of the wallet clock (the proved block time if the wallet clock is unavailable) (`connect.stale`). While Platform can't be read, the wallet clock alone ends an old request, unless this wallet submitted an approval of it. | `ConnectError` |
| `app_connect_quote(link, choice)` | async | `ConnectQuote{request, plan, groups, max_credits, fee, budgets, balance}` for `ConnectChoice{identity, selection, terms}`: the grant's `max_credits` (the update and three sends of the response: a send that may have gone out keeps its reservation), the `fee` (the update and one send), each selected binding's budget (a DashPay profile key 0.002 DASH, the app's keys the rest by their asks), the plan digest and `groups`, the digest of the group facts this quote read: a sheet whose `groups` differs read other group facts, and reads the request again before Approve. A request whose primary binding is the DashPay profile is `connect.unsupported` (the sheet refuses it first); as a second binding the sheet leaves it off until the user adds it. The sheet's refusals; a selection without the primary binding, terms over 5 DASH or a year, or under an hour (`invalid_argument`); a request this identity answered (`connect.answered`); a previous Published grant for the same connection with no key data and at least one enabled or unresolved key (`connect.failed{unverified_key}`, directing the user to review and disconnect the old keys before signing in again); a balance below the fee (`connect.credits{needed, available}`). | `ConnectError` |
| `app_connect_approve(link, choice, grant)` | async | As above, then `ConnectDone{identity, keys_added}`. Emits `EngineEvent::AppConnectProgress{network, wallet_id, request, step, status}` live as each step starts (`Active`) and finishes (`Done`) in order: `Keys` (updating identity keys), `Confirm` (polling Platform to confirm the keys), and `Send` (sealing and publishing the response). The quote's refusals with the grant unused; fresh approval is refused with `platform.unavailable` while Platform funds are off or `platform.restored` while the restore holds Platform funds; refuses with `connect.failed{not_confirmed}` (leaving the grant unused and `pending_disconnect` untouched) while a disconnect is pending for `(identity, request)`, and `connect.failed{pending_write}` while another app on the identity holds an active `pending_disconnect`, for ten minutes after a transfer or withdrawal was signed that may still arrive, and while DashPay Sign keeps a request at the nonce the update would take (chosen as `enable_dashpay_keys`' is) or, where it shares none, a change of the keys at a later one; a grant that is not this wallet's `AppConnect` for the request (`platform.grant_invalid`), below the bound (`platform.grant_exceeded`) or for another plan (`connect.plan_changed`). Requires a mandatory SDK cache refresh (`refresh_cache`) before redeeming the grant or signing. A session key this request derived that is on the identity already is sealed again, never disabled. After the update: keys not shown in time (`connect.failed{not_confirmed}`; the request stays open, and approving it again re-reads the identity first, reusing the keys that landed), a group or encryption key changed (`connect.failed{scope_changed}`), no key to sign the response (`connect.failed{no_response_key}`), a response not published (`connect.send_failed`: kept, keyed by `(wallet, identity, request)`, with its lease and the approved groups, for `app_connect_retry_send`, while persisting `ResponseDelivery::BroadcastUnknown` before broadcast). The keys are made from the identity as it was first read: where another device changed it before the update is signed, the call is `connect.plan_changed`, nothing signed and the grant unused. | `ConnectError` |
| `app_connect_retry_send(link)` | async | Publishes the response an approval sealed and could not send, under that approval's lease and the identity's write lock (keyed by `(wallet, identity, request)`), once the approved groups and the sealed encryption keys are still Platform's (else `connect.failed{scope_changed}`); refuses (`connect.failed{nothing_to_send}`) without touching any parked entry or hold when multiple identities are parked for `(wallet, request)` without an exact hint match or when a hint has no exact match; re-parks the response (`connect.send_failed`) on a lagging read that omits a session key and drops only when disabled or mismatched; a response Platform holds already finishes it. `connect.failed{nothing_to_send}` when none is kept or its lease cannot sign (a lock ends it), `connect.send_failed` again. | `ConnectError` |
| `app_connect_list(identity)` | async | `ConnectedApps{identity, apps, block_time_ms}`: each app this wallet approved for `identity` that still has enabled session keys on Platform, combining local `appconnect.grants` records (`returns_to`, `session_key_data`, approval time) with Platform's proved identity keys (summing proved key budgets for `funding_limit`, taking the latest expiry across all enabled keys or `None` if any enabled key has no expiry) and complete live proved contract/group scopes (paging past 200 members for already-approved groups, degrading gracefully on a group member page failure so Disconnect stays reachable); shows only keys still enabled on Platform, newest approval first. A pending Disconnect remains listed even when all of its keys are already disabled, so it can be confirmed from the wallet. Legacy grants without `session_key_data` use the recorded immutable key IDs, original or extended expiry and bounded session-key restrictions. A legacy Published record can be listed and manually disconnected after the user confirms each quoted key. Renewal automatically revokes only digest-matched keys or keys from Confirmed legacy records. Refused for an identity not in this wallet (`identity.not_found`). | `ConnectError` |
| `app_connect_disconnect_quote(identity, request)` | async | `DisconnectQuote{request, identity_id, identity, revision, keys, needs_legacy_key_confirmation, max_credits, fee, balance, prior_conflict, prior_attempt_conflict, prior_attempt_debit}`: the verified still-enabled AUTHENTICATION session key ids for `request` on `identity` (skipping absent predicted IDs or IDs another key took, with an all-absent snapshot treated as `platform.unavailable` when no Disconnect is pending), the Drive-metered credit fee upper bound for those concrete bound keys at the current proved protocol version (from `ContractGroupInfo` metadata alone for groups and `DataContract` bytes for contracts, splitting multi-key sets over `DISCONNECT_FEE_BOUND` into sub-bound batches and refusing a single key above the bound with `connect.failed{fee_too_high}`. A pending attempt that cannot be safely resent instead quotes a zero-credit confirmation-only check), the identity's balance and proved revision, whether the user must confirm each older key ID, and any known or possible earlier conflict charge (`prior_attempt_conflict`, `prior_attempt_debit`) from a retired attempt. Refuses an unknown app connection (`invalid_argument`), unverified keys and keys that fail the app-session-key restrictions (`connect.failed{unverified_key}`), and insufficient credits (`connect.credits{needed, available}`). | `ConnectError` |
| `app_connect_disconnect(identity, request, grant)` | async | Disables the app's verified AUTHENTICATION session keys on `identity` in a MASTER-signed IdentityUpdate under `grant` (an `AppDisconnect{max_credits, identity, request, revision, confirmed_legacy_keys, prior_conflict}` grant bound to the identity, request, revision and conflict marker from the quote for fresh signing, requiring a passphrase, never quick unlock, yielding only `PlatformIdentity`). Refreshes Platform and identity nonce with proved block heights under the identity's write lock; holds any parked `app_connect_retry_send` response for `(wallet, identity, request)` on authorization so automatic retries cannot fire while refused Disconnects preserve it for explicit sign-in retry, cancelling it once Disconnect is submitted or confirmed disabled; reconciles any in-flight sign-in response document (`response_may_have_landed` on `DisconnectDone`). Enforces one nonce owner per identity across live pending Disconnects, credit transfers, and credit withdrawals (`connect.failed{pending_write}` when another flow holds an unresolved nonce on the identity, a transfer or withdrawal for ten minutes after it was signed; `credits.move_pending` when a transfer/withdrawal meets a live pending Disconnect, for ten minutes after that was signed too; from then on, or where an older version stored it without that time, it gives its `k` as well, as maybe nothing can send it again; a retired conflict reservation gives `k` to the next transfer, withdrawal or change of the keys, another Disconnect's included, as only one of the two can execute. The update signs at this record's own reservation, else at the nonce that `enable_dashpay_keys` would, and waits where that waits (`connect.failed{pending_write}`). Keys disabled by a different update do not prove that the pending Disconnect's nonce was spent, so a reservation survives until Platform proves the nonce spent). A durable Disconnected record without a pending attempt confirms completion without signing and retains any reserved nonce. When every recorded app key is proved disabled or its predicted ID is proved foreign, returns `DisconnectDone{identity, keys_disabled: [], keys_remaining: 0, has_unresolved_keys: false, response_may_have_landed}` without spending credits or sending an update. Persists the signed `IdentityUpdateTransition` before broadcast: on retry, confirmation-only recovery runs without fee checks; revision advance or spent nonce at proved `id_height >= nonce_height` retires `pending_disconnect` (recording `last_conflict` for disclosure on the next re-quoted Disconnect and revoking the presented grant) without auto-resigning (`connect.failed{disconnect_conflict}`), while lagging reads (`id_height < nonce_height`) keep pending (`connect.failed{not_confirmed}`); live fee limits are enforced before rebroadcasting, keeping `pending_disconnect` and checking confirmation on refusal (`connect.failed{pending_fee_too_high}`, `platform.grant_exceeded`, `connect.credits`). Fresh signing is refused before the grant is redeemed with `platform.unavailable` while Platform funds are off or `platform.restored` while the restore holds Platform funds. It requires the grant's opaque `prior_conflict` from the disclosed retry quote to match the record and its revision to match the proved identity before and after the fee lookups (`platform.grant_invalid` on mismatch). The identity proof must reach the nonce proof height, and reuse of a retired nonce also requires proof at or beyond the conflict's recorded nonce tip and height (`platform.unavailable` on lagging proof). A paid update or resend for a legacy Published record requires `confirmed_legacy_keys`. It re-checks every key ID and public data or original or extended legacy expiry (`connect.failed{unverified_key}`), splits multi-key sets over `DISCONNECT_FEE_BOUND` into sub-bound batches (returning the number of verified keys still enabled and whether any recorded key remains unresolved), and polls Platform (0, 2 s, 4 s) to confirm every key in the batch is present, matching, and disabled (`connect.failed{not_confirmed}` if unseen in time). | `ConnectError` |

### 2.16 Marketplace (`marketplace.rs`; #1386)

| Call | Kind | Description | Errors |
|---|---|---|---|
| `refresh_usernames(identity)` | async | Run the wallet's DPNS marketplace sync. If this wallet identity still has no main name, verify absence with a separate Platform query: a skipped page, failed query or owned name not yet loaded cannot establish absence. The whole check has a 30-second timeout. Read `identities()` for owned names and the local primary. | `NameError` |
| `search_marketplace_names(prefix, limit, start_after)` | async | Browse DPNS names with their sale state, ordered by normalized label. An empty prefix browses alphabetically. `start_after` is the last returned document id for cursor pagination. The limit is capped to 100. **Implemented (#1386).** | `NameError` |
| `marketplace_name_state(name)` | async | The marketplace state of a single DPNS name: its document id, label, owner, sale price (if listed) and timestamps. Ends within 30 s (`READ_BUDGET`), else `platform.timeout`: the wait ends from outside the read, so a proof waiting for SPV cannot hold it. A proof's wait for SPV to verify its quorum ends at 10 s (`INTERACTIVE_QUORUM_WAIT`), also `platform.timeout`. **Implemented (#1386).** | `NameError` |
| `marketplace_name_history(name)` | async | The trade history of a DPNS name: registrations, price changes, purchases and transfers, ordered by block time. **Implemented (#1386).** | `NameError` |
| `set_name_price(identity, name, price, grant)` | async | List a DPNS name for sale at `price` credits. Resolves the identity via the wallet's managed identities (watched-only refused). Charges `DOCUMENT_10K_CREDITS` against the grant's credit cap. **Implemented (#1386).** | `NameError` |
| `delist_name(identity, name, grant)` | async | Remove a DPNS name from sale. Resolves the identity via the wallet's managed identities. Charges `DOCUMENT_10K_CREDITS` against the grant's credit cap. An unlisted name is `platform.not_for_sale`. **Implemented (#1386).** | `NameError` |
| `purchase_name(identity, name, expected_price, grant)` | async | Purchase a DPNS name at `expected_price` credits. Resolves the identity. Charges `expected_price + DOCUMENT_10K_CREDITS` (overflow refused) against the grant's credit cap. A listing at another price is `platform.price_changed` and an unlisted one `platform.not_for_sale`, from the library's pre-flight read or Platform's consensus refusal (DPP 40109, 40108); neither executed. **Implemented (#1386).** | `NameError` |
| `transfer_name(identity, name, recipient, grant)` | async | Transfer a DPNS name to another identity. Resolves both identities. Charges `DOCUMENT_10K_CREDITS` against the grant's credit cap. **Implemented (#1386).** | `NameError` |
| `old_identity_check(identity, key)` | async | What `key`, one private key (WIF or 64 hex) of an identity the wallet need not hold, can do for that identity's usernames before they move to `identity`, one of this wallet's (`identity.not_found` otherwise; `platform.signer_unavailable` for a wallet without its seed). The holder is found by the key's hash, unique keys first. The refusals are answers, not errors: `NotAKey`, `WrongNetwork`, `NoIdentity`, `SameIdentity`, `MasterKey`, `KeyCannotSign` (purpose, level, disabled, expired or bound elsewhere) and `NoUsernames`; `Ready` names the old identity and the labels it owns. The key is used for the call and never stored. Ends within 30 s (`READ_BUDGET`), else `platform.timeout`. | `NameError` |
| `old_identity_transfer(identity, from, name, key)` | async | Transfer the DPNS name `name` to `identity`, one of this wallet's, from `from`, the identity `old_identity_check` named and the user confirmed, which signs with `key` and pays the fee. A name `from` no longer owns is `invalid_argument`, also when another identity sharing the key owns it. Takes no grant: the wallet signs and spends nothing. Refuses a wallet without its seed (`platform.signer_unavailable`), which could not manage the name. Checks the key and the owner again before signing. A failure is settled by a proved read of the owner (`platform.broadcast_unknown` when that read fails after an `internal` one), so a lost answer that executed is a success, and so is a name `identity` already owns. A read of the name that failed is `platform.unavailable`. A lock does not stop a move under way: it uses no key of the wallet. | `NameError` |
| `takeover_check(key)` | async | What `key`, one private key (WIF or 64 hex) of an identity the wallet need not hold, can do to bring that identity into this wallet. `platform.signer_unavailable` for a wallet without its seed. The holder is found as `old_identity_check` finds it. The refusals are answers: `NotAKey`, `WrongNetwork`, `NoIdentity`, `AlreadyHere` (also after a try whose answer was lost: a MASTER key found disabled searches the phrase's identities first), `LeftWallet` (the wallet's own identity once, with its keys replaced since: Platform takes a unique key once, so it cannot come back), `NotMaster`, `KeyOff` and `TooManyKeys` (more enabled keys than Platform's 10 disabled at once). `Ready` has the labels it owns (may be none), its balance and `max_fee`, both in credits, and whether it sent contact requests, which stay with the old wallet's keys. Nothing is signed. Ends within 30 s (`READ_BUDGET`), else `platform.timeout`. | `RegistrationError` |
| `take_over_identity(identity, key, grant)` | async | Make `identity`, which `takeover_check` named, this wallet's. One IdentityUpdate, signed with `key`, its MASTER key, adds the registration's six keys, with ids after the last it had, and disables every enabled key. Usernames, balance, profile and tokens stay with the identity, whose balance pays. `grant` is a `PlatformOp` grant of `max_credits` ≥ `max_fee`, for the new keys' proofs of possession. The new MASTER key is the one of slot 0 at the next free identity index, whatever its id, so discovery finds the identity from the phrase; the others are derived at their ids. The phrase is searched before anything is signed, and an identity already here is a success. A failure is settled by a proved read of the identity's keys (`platform.broadcast_unknown` when that read fails after an `internal` one, or when the update landed and four searches did not find the identity yet), so it can be tried again; the next start searches for it too. A key that cannot do it is `invalid_argument`, and so is a wallet whose next free identity index a restore from the phrase would not reach. | `RegistrationError` |

### 2.17 Platform tokens (`tokens.rs`; #1608)

No Platform query lists the tokens an identity holds, so the wallet keeps a watch list: this build's shortlist for the network, then the tokens the user added (app.sqlite, the wallet's scope, keys `tokens.added.<id>`). Every read is proved: the token's contract and position (which must derive its id, else `platform.proof_invalid`), its configuration, balances and transfer documents. Identity transfers take a one-use Platform grant and the sender’s identity write lock.

| Call | Kind | Description | Errors |
|---|---|---|---|
| `token_balances(identity?)` | async | `Vec<TokenBalance{token_id, source, token, unreadable, balance, shielded_balance, shielded_reserved}>`: each listed token as its contract configures it (`TokenInfo{token_id, contract_id, position, name, plural_name, decimals, keeps_transfer_history, source}`, read at most 8 at once) with `identity`'s proved balance in the token's smallest unit; a proved absence is 0. A token Platform refuses stays as a row with `token` and `balance` `None`, so a user-added one can be removed; `unreadable` says why: `NotFound` for `invalid_argument` (Platform proved it has no such token, or no configuration at its position), `Unverified` for `proof_invalid` (the answer did not verify, or its contract and position do not derive the token's id); any other failure fails the call. `balance` is also `None` for a key the proof did not answer, which Drive's verifier does not let through today. `identity`, when given, must be one of the wallet's (`identity.not_found`); without it `balance` is `None`. For a token with a Shielded pool, `shielded_balance` is the main Shielded account's spendable notes once the pool scan covers the pool (`None` before), and `shielded_reserved` the notes a pending spend holds; the pool read waits up to 30 s without aborting, and past it the rows come without Shielded balances. The list is read once first, within 30 s; the read then ends within 30 s for each 8 listed tokens and 30 s for the balances, else `platform.timeout`. Its proofs' waits for SPV to verify a quorum share one deadline per read, 10 s per round counted from that read's start (`INTERACTIVE_QUORUM_WAIT`): 10 s for the list read, then 10 s for each 8 listed tokens and 10 s for the balances; past it, `platform.timeout`. (#3242) A close ends the read of the tokens and balances (`network_not_open`) and waits for the pool read, which may bind the Shielded accounts. **Implemented (#1608).** | `PlatformError` |
| `token_history(identity, token)` | async | `TokenHistory{token, kept, transfers}`: `identity`'s transfers of a listed token from the token-history contract, both ways, newest first, at most 50; a transfer to itself is one row. `kept: false` with no rows when the token does not keep transfer history. A token not on the list is `invalid_argument`. The read ends within 60 s, else `platform.timeout`. Its proofs' waits for SPV to verify a quorum share one deadline, 20 s from the read's start (10 s per round, `INTERACTIVE_QUORUM_WAIT`); past it, `platform.timeout`. **Implemented (#1608).** | `PlatformError` |
| `add_token(token, add)` | async | Adds `token` to the wallet's list once Platform proves its contract and configuration, and returns it; a listed token is returned as it is. `add` is the host's id for this add (not blank, at most 64 characters, else `invalid_argument`), which `cancel_add_token` names; an add cancelled meanwhile is `platform.cancelled`, never a success. An unknown token or one past 50 added is `invalid_argument`; the cap is checked again with the write, on the engine runtime under the session and the wallet lifecycle. Platform's answer is waited for up to 30 s, else `platform.timeout`, adding nothing; the wait ends from outside the read, so a proof waiting for SPV cannot hold it. A proof's wait for SPV to verify its quorum ends at 10 s (`INTERACTIVE_QUORUM_WAIT`), also `platform.timeout`. **Implemented (#1608).** | `PlatformError` |
| `cancel_add_token(token, add)` | async | Drops the `add_token` `add` of `token` if still in flight (the user left it or edited the ID): that add returns `platform.cancelled` and adds nothing; other adds, of the same token too, go on. A row its write created is deleted after the write, unless another add wrote it or found it listed since; a token the list held before the add, or another add's row, stays. Without such an add, a no-op. **Implemented.** | `PlatformError` |
| `remove_token(token)` | async | Removes a token the user added; a shortlisted token is `invalid_argument`, one not on the list a no-op. **Implemented (#1608).** | `PlatformError` |
| `shielded_token_quote(token, amount, recipient)` | async | The fee in Shielded credits and its grant for a transfer from the watched token pool. The token's proved configuration is read within 30 s and the pool quote waits up to 30 s without aborting, else `platform.timeout`. `shielded.invalid_address`, then `shielded.spend_pending` as `shielded_token_transfer` refuses it. | `ShieldedError` |
| `shielded_token_transfer(token, amount, recipient, grant)` | async | Send to a Shielded address with the quoted grant. `shielded.not_synced{journal}` while the dispatch journal is not read and `shielded.unrecorded_spend` while the wallet holds an unrecorded spend (never confirmable here), then `shielded.spend_pending` while an earlier Shielded spend of any of the wallet's accounts has not settled (reserved notes, a retained signed transition, or a journaled dispatch not yet proved; a read failure refuses too), before the quote, the grant or a key: a transfer of unknown result may still go through, and a second would spend other notes. An accepted transfer remains pending until sync; `platform.broadcast_unknown` when its result and what the library holds of it cannot be told, which the caller treats as pending, never as not sent. | `ShieldedError` |
| `token_transfer(identity, token, amount, recipient, note, grant)` | async | Transfer a listed token to a different identity. The amount is a positive count of smallest units within the proved balance and Platform’s transfer limit. Only tokens with history accept a public note. The grant covers the document fee reserve. Returns the proved transfer document id or `None` when execution is uncertain, including for tokens without history. Do not retry a pending transfer automatically. | `PlatformError` |

### 2.18 Transition signing (`app_sign.rs`; DIP pasta-app-connect)

Signs and broadcasts a caller-built unsigned identity-signed `StateTransition` delivered by a `dashpay://sign` URI. The transition is decoded with a depth limit, checked against the wallet's network before any Platform read, checked against `exp` using both the wallet clock and Platform's proved block time, and matched to the holding wallet without ever switching wallets silently. Signing requires a passphrase-only `AppSign` grant bound to `(identity, transition_hash, key_id)`, redeems the grant only when the vault holds that exact key, and narrows the signer to that single key id. Failed broadcasts with uncertain outcomes park the signed bytes and never answer `ac=stale` or `ac=failed` if a retry cannot prove confirmation.

| Call | Kind | Semantics | Errors |
|---|---|---|---|
| `app_sign_sheet(link)` | async | `SignSheet{identity_id, identity, username, transition_hash_bytes, transition_hash, signing_key, app_id, app_owner, expires_at_secs, block_time_ms, kind, summary, summary_amount, warnings, fields, items, raw_fields_json, description_complete, user_fee_increase}`: decodes the unsigned identity-signed transition, locates its owner identity in the active wallet (or names another holding wallet via `sign.wrong_wallet`), selects the lowest-privilege eligible unbound/unlimited ECDSA key matching Platform's requirements, and produces plain-language fields, warnings (`MasterKey`, `FeeIncrease`, `MovesFunds`, `PartialDescription`), and full decoded JSON. A document action on the DPNS or DashPay contract is said in words (`app_sign_system.rs`) from the document Platform holds now: the username it lists, takes off sale (a transfer to its owner), gives away or buys, the address it publishes; one without words says so and warns. Every token action has words of its own (`app_sign_tokens.rs`); a direct-purchase price is said for one whole token. A key that is added or gets new limits says what it can do with the usernames, profile and contacts; one with no bounds also with the balance and, when CRITICAL, with tokens. `UpdatePrice` counts as `MovesFunds`. A `userFeeIncrease` above 100% is `sign.fee_too_high`. | `SignError` |
| `app_sign_approve(link, grant)` | async | Re-verifies network, `exp`, identity ownership, protocol version, and the `AppSign` grant's `(identity, transition_hash, key_id)` binding against the selected signing key, redeems the grant only while holding that exact key, signs the transition as given, broadcasts it with proof confirmation, and parks the signed bytes on transient broadcast failure or insufficient credits. | `SignError` |
| `app_sign_retry_broadcast(link)` | async | Re-broadcasts the identical parked signed bytes under the identity write lock without re-checking `exp` or re-signing; when a prior broadcast had an ambiguous outcome and Platform now refuses the retry with stale/rejected, probes Platform for a proof of the signed transition and returns `Ok(SignDone)` if confirmed or `sign.outcome_unknown` (never `sign.stale` or `sign.rejected`) otherwise. | `SignError` |
| `app_sign_forget(link)` | async | The person closed the sheet: drops the parked signed bytes of `link`, under the identity write lock, so after a send or a retry that runs. They are sent no more, and nothing waits for their nonce. A request whose outcome is not known stays marked so: the same one again needs a new approval and is never `sign.stale`. A lock or a closed connection drops nothing. | `SignError` |

## 3. Surface (generated)

The exact public surface: records, enums, error enums, signatures and the headers of every trait impl, with the
`derive`, `serde` and `cfg` attributes that fix what a binding and the JSON see. Do not edit by hand (see the top of
this file).

<!-- BEGIN GENERATED: dashpay-surface -->

```rust
// src/platform/app_connect.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectFailure {
    KeyConflict,
    NotConfirmed,
    NoResponseKey,
    NothingToSend,
    ScopeChanged,
    UnverifiedKey,
    FeeTooHigh,
    DisconnectConflict,
    PendingFeeTooHigh,
    PendingWrite,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectTerms {
    pub funding_limit: u64,
    pub expires_at_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectChoice {
    pub identity: String,
    pub selection: Vec<u8>,
    pub terms: ConnectTerms,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectLevel {
    Critical,
    High,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectScope {
    Contract { contract: String, tokens: bool },
    DocumentType { contract: String, document_type: String },
    Profile,
    Group(ConnectGroup),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectGroup {
    pub group: String,
    pub owner: String,
    pub admins: Vec<String>,
    pub contracts: Vec<String>,
    pub document_types: Vec<ConnectDocumentType>,
    pub tokens: Vec<ConnectToken>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDocumentType {
    pub contract: String,
    pub document_type: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectToken {
    pub contract: String,
    pub position: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectTokenCharge {
    pub token_name: String,
    pub max_amount: u64,
    pub decimals: u8,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectTokenCost {
    None,
    Known { charges: Vec<ConnectTokenCharge>, mutable: bool },
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectBinding {
    pub index: u8,
    pub primary: bool,
    pub level: ConnectLevel,
    pub scope: ConnectScope,
    pub token_cost: ConnectTokenCost,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectIdentity {
    pub identity: String,
    pub username: String,
    pub balance: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectSheet {
    pub request: String,
    pub app_id: String,
    pub label: String,
    pub app_owner: String,
    pub identities: Vec<ConnectIdentity>,
    pub bindings: Vec<ConnectBinding>,
    pub encryption: bool,
    pub terms: ConnectTerms,
    pub max_funding_limit: u64,
    pub max_expires_at_ms: u64,
    pub earlier_approval: Option<ConnectChoice>,
    pub block_time_ms: u64,
    pub groups: [u8 ; 32],
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectQuote {
    pub request: [u8 ; 20],
    pub plan: [u8 ; 32],
    pub groups: [u8 ; 32],
    pub max_credits: u64,
    pub fee: u64,
    pub budgets: Vec<u64>,
    pub balance: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDone {
    pub identity: String,
    pub keys_added: Vec<KeyID>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedAppKey {
    pub key_id: KeyID,
    pub level: ConnectLevel,
    pub scope: ConnectScope,
    pub budget: Option<u64>,
    pub expires_at_ms: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedApp {
    pub request: String,
    pub app_id: String,
    pub label: String,
    pub returns_to: Option<String>,
    pub identity: String,
    pub keys: Vec<ConnectedAppKey>,
    pub funding_limit: u64,
    pub expires_at_ms: Option<u64>,
    pub approved_at_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedApps {
    pub identity: String,
    pub apps: Vec<ConnectedApp>,
    pub block_time_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectQuote {
    pub request: [u8 ; 20],
    pub identity_id: [u8 ; 32],
    pub identity: String,
    pub revision: u64,
    pub keys: Vec<KeyID>,
    pub needs_legacy_key_confirmation: bool,
    pub max_credits: u64,
    pub fee: u64,
    pub balance: u64,
    pub prior_conflict: Option<[u8 ; 16]>,
    pub prior_attempt_conflict: bool,
    pub prior_attempt_debit: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectDone {
    pub identity: String,
    pub keys_disabled: Vec<KeyID>,
    pub keys_remaining: u32,
    pub has_unresolved_keys: bool,
    pub response_may_have_landed: bool,
}
impl From<ConnectRefusal> for ConnectError;
impl std::fmt::Debug for ConnectUpdateSigner;
impl Signer<IdentityPublicKey> for ConnectUpdateSigner;
impl From<KeyChangeWaits> for ConnectError;
impl DashPay {
    pub async fn app_connect_sheet(&self, link: ConnectUri) -> Result<ConnectSheet, ConnectError>;
    pub async fn app_connect_quote(&self, link: ConnectUri, choice: ConnectChoice) -> Result<ConnectQuote, ConnectError>;
    pub async fn app_connect_approve(&self, link: ConnectUri, choice: ConnectChoice, grant: String) -> Result<ConnectDone, ConnectError>;
    pub async fn app_connect_retry_send(&self, link: ConnectUri) -> Result<ConnectDone, ConnectError>;
    pub async fn app_connect_list(&self, identity: String) -> Result<ConnectedApps, ConnectError>;
    pub async fn app_connect_disconnect_quote(&self, identity: String, request: String) -> Result<DisconnectQuote, ConnectError>;
    pub async fn app_connect_disconnect(&self, identity: String, request: String, grant: String) -> Result<DisconnectDone, ConnectError>;
}
// src/platform/app_sign.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignKeyInfo {
    pub key_id: KeyID,
    pub purpose: String,
    pub security_level: String,
    pub key_type: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignSheet {
    pub identity_id: [u8 ; 32],
    pub identity: String,
    pub username: Option<String>,
    pub transition_hash_bytes: [u8 ; 32],
    pub transition_hash: String,
    pub signing_key: SignKeyInfo,
    pub app_id: Option<String>,
    pub app_owner: Option<String>,
    pub expires_at_secs: u64,
    pub block_time_ms: u64,
    pub kind: String,
    pub summary: String,
    pub summary_amount: Option<String>,
    pub warnings: Vec<SignWarning>,
    pub fields: Vec<SignField>,
    pub items: Vec<SignItem>,
    pub raw_fields_json: String,
    pub description_complete: bool,
    pub user_fee_increase: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignDone {
    pub identity: String,
    pub key_id: KeyID,
    pub transaction_id: String,
}
impl DashPay {
    pub async fn app_sign_sheet(&self, link: SignUri) -> Result<SignSheet, SignError>;
    pub async fn app_sign_approve(&self, link: SignUri, grant: String) -> Result<SignDone, SignError>;
    pub async fn app_sign_retry_broadcast(&self, link: SignUri) -> Result<SignDone, SignError>;
    pub async fn app_sign_forget(&self, link: SignUri) -> Result<(), SignError>;
}
// src/platform/app_sign_describe.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignWarning {
    MasterKey,
    FeeIncrease,
    MovesFunds,
    PartialDescription,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignField {
    pub label: String,
    pub value: String,
    pub mono: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignItem {
    pub heading: String,
    pub fields: Vec<SignField>,
    pub warning: Option<String>,
}
// src/platform/contacts.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Stranger,
    Contact,
    PendingOutgoing,
    PendingIncoming,
    Ignored,
    IsSelf,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactQuery {
    pub sections: Vec<ContactSection>,
    pub sort: ContactSort,
    pub text: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactSection {
    Requests,
    Contacts,
    Pending,
    Hidden,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactSort {
    DisplayName,
    Username,
    DateAdded,
    LastActivity,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactsPage {
    pub sections: Vec<ContactSectionPage>,
    pub updating: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSectionPage {
    pub section: ContactSection,
    pub contacts: Vec<ContactSummary>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSummary {
    pub contact: String,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub alias: Option<String>,
    pub relation: Relation,
    pub hidden: bool,
    pub channel: ChannelState,
    pub since: Option<u64>,
    pub last_activity_at: Option<u64>,
    pub unverified: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelState {
    NotEstablished,
    SetupPending,
    Ready,
    Broken,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactDetail {
    pub summary: ContactSummary,
    pub profile: Option<Profile>,
    pub private_details: PrivateDetails,
    pub publish_state: PublishState,
    pub request_sent_at: Option<u64>,
    pub request_received_at: Option<u64>,
    pub payment_lock: Option<PaymentLock>,
    pub usernames: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PrivateDetails {
    pub alias: Option<String>,
    pub note: Option<String>,
    pub hidden: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishState {
    Local,
    Published,
    DeferredUntilTwoContacts,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    Ok,
    NoDashPayKeys,
    IsSelf,
    AlreadyContact,
    PendingOutgoing,
    PendingIncoming,
    PrivateRequest,
    ContactCannotReceive,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RequestOutcome {
    Pending { request: String },
    Established { request: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedContact {
    pub identity: String,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub code: ScannedCode,
    pub relation: Relation,
    pub unverified: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScannedCode {
    UserLink,
    AutoAcceptClaim { scan: String, expires_at: u64 },
}
impl DashPay {
    pub fn contacts(&self, identity: String, q: ContactQuery) -> Result<ContactsPage, ContactError>;
    pub fn contact(&self, identity: String, contact: String) -> Result<Option<ContactDetail>, ContactError>;
    pub fn pending_setup_count(&self) -> Result<u32, ContactError>;
    pub fn my_user_link(&self, identity: String) -> Result<String, ContactError>;
    pub async fn verify_scanned(&self, text: BearerSecret) -> Result<ScannedContact, ContactError>;
}
impl DashPay {
    pub async fn eligibility(&self, identity: String, contact: String) -> Result<Eligibility, ContactError>;
    pub async fn send_request(&self, identity: String, to: String, scan: Option<String>, username: Option<String>, grant: String) -> Result<RequestOutcome, ContactError>;
    pub async fn accept_request(&self, identity: String, from: String, grant: String) -> Result<RequestOutcome, ContactError>;
    pub async fn ignore(&self, identity: String, contact: String) -> Result<(), ContactError>;
    pub async fn unignore(&self, identity: String, contact: String) -> Result<(), ContactError>;
    pub async fn set_private_details(&self, identity: String, contact: String, d: PrivateDetails, grant: Option<String>) -> Result<PublishState, ContactError>;
    pub async fn enable_dashpay_keys(&self, identity: String, grant: String) -> Result<(), ContactError>;
}
// src/platform/credits.rs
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
    pub fn as_str(self) -> &'static str;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostTable {
    pub protocol_version: u32,
    pub contact_request: u64,
    pub profile_update: u64,
    pub contact_info: u64,
    pub enable_dashpay_keys: u64,
    pub credits_per_duff: u64,
    pub top_up_fee: u64,
    pub top_up_min_duffs: u64,
    pub platform_top_up_reserve: u64,
    pub low_credits: u64,
    pub empty_credits: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditLevel {
    Ok,
    Low,
    Empty,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpQuote {
    pub fee_duffs: u64,
    pub total_duffs: u64,
    pub credits: u64,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpOutcome {
    pub txid: String,
    pub state: TopUpState,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TopUpState {
    Applied { credits_added: Option<u64>, balance: Option<u64> },
    AlreadyApplied { balance: Option<u64> },
    ConsumptionUnknown { balance: Option<u64> },
    ProofWaiting,
    NotApplied { error: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTopUp {
    pub txid: String,
    pub identity: Option<String>,
    pub identity_index: u32,
    pub duffs: u64,
    pub proved: bool,
    pub consumption_unknown: bool,
    pub #[serde(default)] proved_unused: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckTopUpFunding {
    pub step: String,
    pub identity_index: u32,
    pub identity: Option<String>,
    pub state: DispatchState,
    pub worked_on: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WithdrawAmount {
    All,
    Credits { credits: u64 },
    QuotedAll { credits: u64, max_credits: u64 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FundAmount {
    Duffs { duffs: u64 },
    All,
    AllWithMixed,
    QuotedAll { coin_set: [u8 ; 32] },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMax {
    pub inputs: u32,
    pub left_duffs: u64,
    pub arriving_duffs: u64,
    pub held_duffs: u64,
    pub held_reason: Option<MaxHeldReason>,
    pub coin_set: [u8 ; 32],
    pub mixed_duffs: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoreMaxArrivalBlock {
    Held,
    InputCap,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMaxShort {
    pub duffs: u64,
    pub left_duffs: u64,
    pub arriving_duffs: u64,
    pub arriving_clears: bool,
    pub arriving_block: Option<CoreMaxArrivalBlock>,
    pub held_duffs: u64,
    pub held_reason: Option<MaxHeldReason>,
    pub other_arriving_duffs: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawQuote {
    pub credits: u64,
    pub fee_credits: u64,
    pub expected_duffs: u64,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawOutcome {
    pub credits: u64,
    pub expected_duffs: Option<u64>,
    pub remaining_credits: Option<u64>,
    pub withdrawal: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawToPlatformQuote {
    pub credits: u64,
    pub fee_credits: u64,
    pub to: String,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpFromPlatformQuote {
    pub credits: u64,
    pub fee_credits: u64,
    pub debit_credits: u64,
    pub inputs: Vec<PlatformAddressRow>,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpFromPlatformOutcome {
    pub id: String,
    pub credits: u64,
    pub fee_credits: Option<u64>,
    pub state: PlatformActivityState,
    pub may_land: bool,
    pub balance: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawToPlatformOutcome {
    pub credits: u64,
    pub to: String,
    pub remaining_credits: Option<u64>,
    pub transition: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawalStatus {
    Queued,
    Pooled,
    Broadcasted,
    Complete,
    Expired,
    Failed,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withdrawal {
    pub id: String,
    pub credits: Option<u64>,
    pub expected_duffs: Option<u64>,
    pub to: Option<String>,
    pub status: WithdrawalStatus,
    pub created_at: Option<u64>,
    pub updated_at: Option<u64>,
}
impl DashPay {
    pub fn cost_table(&self) -> Result<CostTable, CreditsError>;
    pub async fn top_up_quote(&self, identity: String, duffs: u64) -> Result<TopUpQuote, CreditsError>;
    pub async fn top_up(&self, identity: String, duffs: u64, grant: String) -> Result<TopUpOutcome, CreditsError>;
    pub async fn pending_top_ups(&self) -> Result<Vec<PendingTopUp>, CreditsError>;
    pub async fn stuck_top_up_fundings(&self) -> Result<Vec<StuckTopUpFunding>, CreditsError>;
    pub async fn resume_top_up(&self, txid: String, grant: String) -> Result<TopUpOutcome, CreditsError>;
    pub async fn resolve_top_up(&self, txid: String) -> Result<(), CreditsError>;
    pub async fn withdraw_quote(&self, identity: String, amount: WithdrawAmount) -> Result<WithdrawQuote, CreditsError>;
    pub async fn withdraw(&self, identity: String, to: String, amount: WithdrawAmount, grant: String) -> Result<Undelivered<WithdrawOutcome>, CreditsError>;
    pub async fn withdrawal_delivered(&self, receipt: String) -> Result<(), CreditsError>;
    pub async fn withdraw_to_platform_quote(&self, identity: String, amount: WithdrawAmount) -> Result<WithdrawToPlatformQuote, CreditsError>;
    pub async fn withdraw_to_platform(&self, identity: String, to: String, amount: WithdrawAmount, grant: String) -> Result<Undelivered<WithdrawToPlatformOutcome>, CreditsError>;
    pub async fn top_up_from_platform_quote(&self, identity: String, amount: WithdrawAmount) -> Result<TopUpFromPlatformQuote, CreditsError>;
    pub async fn top_up_from_platform(&self, identity: String, amount: WithdrawAmount, fee_input: Option<PlatformAddressRow>, grant: String) -> Result<TopUpFromPlatformOutcome, CreditsError>;
    pub async fn withdrawals(&self, identity: String) -> Result<Vec<Withdrawal>, CreditsError>;
}
// src/platform/dashpay.rs
pub struct DashPay {
    ..
}
impl NetworkSession {
    pub fn dashpay(self: &Arc<Self>, wallet_id: WalletId) -> Arc<DashPay>;
}
impl DashPay {
    pub fn wallet_id(&self) -> WalletId;
}
#[derive(serde::Deserialize)]
#[serde(from = "String")]
pub struct BearerSecret(..);
impl BearerSecret {
    pub fn new(secret: String) -> Self;
    pub fn from_utf8(mut bytes: Zeroizing<Vec<u8>>) -> Result<Self, PlatformError>;
    pub fn expose(&self) -> &str;
}
impl From<String> for BearerSecret;
impl std::fmt::Debug for BearerSecret;
// src/platform/errors.rs
pub use super::shielded::{ ShieldedStoreClosed, ShieldedSyncWait };
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    Unavailable,
    SessionOff,
    Timeout,
    ProofInvalid,
    TrustMismatch,
    ContextUnavailable,
    SignerUnavailable,
    SeedMismatch,
    InsufficientCredits { needed: u64, available: u64 },
    GrantInvalid,
    GrantExceeded { purpose: BudgetPurpose, needed: u64, remaining: u64 },
    BroadcastUnknown { artifact: String },
    WillBeSent { artifact: String },
    Cancelled,
    Restored,
    NeedsGrant { purpose: BudgetPurpose },
    LeaseRevoked { cause: RevokeCause },
    LeaseExpired,
    FeatureOff { feature: String },
    SyncNotReady { state: super::PaymentSync },
    NotImplemented { call: String },
    PriceChanged { expected: u64, listed: u64 },
    NotForSale,
    Identity(IdentityError),
    Profile(ProfileError),
    InvalidArgument { detail: String },
    NetworkNotOpen,
    WalletNotFound,
    GapLimit,
    RescanInterrupted,
    Storage { detail: String },
    Internal { detail: String },
}
impl PlatformError {
    pub fn code(&self) -> &'static str;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdentityError {
    NotFound,
    KeysMissing { purpose: KeyPurpose },
}
impl IdentityError {
    pub fn code(&self) -> &'static str;
}
impl From<IdentityError> for PlatformError;
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    TooLong { field: ProfileField, length: u32, max: u32 },
    Empty,
    Conflict { current: Option<Box<Profile>> },
    UnsupportedContract,
}
impl ProfileError {
    pub fn code(&self) -> &'static str;
}
impl From<ProfileError> for PlatformError;
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistrationError {
    InProgress { draft: String },
    FundingInsufficient { needed: u64, available: u64, held: Option<u64>, held_reason: Option<super::credits::MaxHeldReason> },
    CoinsLocked,
    CoinsChanged,
    IslockTimeout,
    Recoverable { draft: String },
    AlreadyHasUsername,
    IdentityFound,
    IdentityOutOfReach,
    IdentityUnchecked,
    Unsupported,
    FundedElsewhere,
    FundingCancelled,
    NotSynced,
    FundingUnknownRecent { draft: String, wait_secs: Option<u64> },
    ShieldedNotReady { reason: ShieldedCheck, ready_at: Option<u64> },
    QuoteChanged,
    Refunded,
    PaymentConsumed,
    RegisteredElsewhere,
    Name(NameError),
    Invitation(InvitationError),
    Credits(CreditsError),
    Platform(PlatformError),
}
impl RegistrationError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
impl From<NameError> for RegistrationError;
impl From<InvitationError> for RegistrationError;
impl From<CreditsError> for RegistrationError;
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    Invalid { rules: Vec<UsernameRule> },
    Taken,
    ContestOpen,
    Locked,
    UnavailableForInvite,
    Platform(PlatformError),
}
impl NameError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContactError {
    Ineligible { reason: Eligibility },
    AlreadyContact,
    RequestPending,
    IsSelf,
    ChannelBroken,
    PaymentLocked { txid: String },
    ScanExpired,
    ScanUnverified,
    NoUsername,
    DetailsTooLong { bytes: u32, max: u32 },
    Shielded(ShieldedError),
    Credits(Box<CreditsError>),
    Platform(PlatformError),
}
impl From<ShieldedError> for ContactError;
impl From<CreditsError> for ContactError;
impl ContactError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvitationError {
    Invalid,
    Claimed,
    Expired,
    AlreadyHasIdentity,
    Platform(PlatformError),
}
impl InvitationError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    Network,
    Unsupported,
    Invalid,
    Stale,
    Protocol,
    NoIdentity,
    Hint,
    Owner,
    Answered,
    Credits { needed: u64, available: u64 },
    PlanChanged,
    SendFailed,
    Failed { failure: ConnectFailure },
    Platform(PlatformError),
}
impl ConnectError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
    pub fn keeps_open(&self) -> bool;
    pub fn status(&self) -> Option<dw_uri::connect::Status>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    Network,
    Unsupported,
    Invalid,
    Stale,
    UnknownIdentity { identity: String },
    WrongWallet { wallet_id: String, wallet_name: String, identity: String, username: Option<String> },
    NoEligibleKey,
    FeeTooHigh,
    Answered,
    Credits { needed: u64, available: u64 },
    BroadcastFailed,
    OutcomeUnknown,
    NothingToRetry,
    Rejected,
    Platform(PlatformError),
}
impl SignError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
    pub fn keeps_open(&self) -> bool;
    pub fn status(&self) -> Option<dw_uri::connect::Status>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AvatarError {
    TooLarge,
    Unsupported,
    FetchFailed,
    HashMismatch,
    UploadUnconfigured,
    Platform(PlatformError),
}
impl AvatarError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreditsError {
    FundingInsufficient { needed: u64, available: u64, held: Option<u64>, held_reason: Option<super::credits::MaxHeldReason> },
    BelowMinimum { min: u64, max: Option<CoreMaxShort> },
    CoinsLocked,
    MaxHeld { reason: MaxHeldReason },
    TopUpPending { txid: String },
    WithdrawalOutOfRange { min: u64, max: u64 },
    WithdrawalLanded { artifact: String },
    EarlierWithdrawalUnknown,
    EarlierUnknown,
    MovePending { id: String },
    RecipientInvalid { reason: super::platform_addresses::RecipientProblem },
    SendOutOfRange { min: u64 },
    QuoteChanged,
    TipChanged,
    FundPending { txid: String },
    TooManyInputs { inputs: u64, max: u64 },
    CoinsChanged,
    MixingActive,
    MoveRunning,
    PreflightRefused,
    RulesUnsupported,
    Shielded(ShieldedError),
    Platform(PlatformError),
}
impl From<ShieldedError> for CreditsError;
impl CreditsError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShieldedError {
    NotActive { protocol_version: u32, activation_version: u32 },
    NotSynced { reason: ShieldedSyncWait },
    InvalidAddress { detail: String },
    InsufficientFunds { needed: u64, available: u64 },
    FundingInsufficient { needed: u64, available: u64, held: Option<u64>, held_reason: Option<super::credits::MaxHeldReason> },
    BelowMinimum { min: u64, max: Option<CoreMaxShort> },
    CoinsLocked,
    MaxHeld { reason: MaxHeldReason },
    ShieldPending { txid: String },
    EarlierStep { artifact: String, sending: bool },
    TooManyInputs { inputs: u64, max: u64 },
    TooManyNotes { notes: u64, max: u64, most: u64 },
    MoveUnderMinimum { min: u64, most: u64 },
    PoolTooSmall { notes: u64, required: u64 },
    UnrecordedSpend,
    TipPending,
    EarlierOpen { txid: String },
    EarlierUnconfirmed { txid: String },
    EarlierArrived { txid: String },
    EarlierUnchecked { txid: String },
    PaidSince(Box<super::shielded::FinishReview>),
    PaidSinceUnread { txid: String },
    SpendPending,
    SpendRefused,
    MixingActive,
    NothingToMove,
    CoinsUnconfirmed { coins: u64 },
    MoveRunning,
    CoinsChanged,
    StoreClosed { reason: ShieldedStoreClosed },
    Platform(PlatformError),
}
impl ShieldedError {
    pub fn code(&self) -> &'static str;
    pub fn platform(&self) -> Option<&PlatformError>;
}
impl From<dash_sdk::Error> for PlatformError;
impl From<platform_wallet::PlatformWalletError> for PlatformError;
impl From<dw_vault::VaultError> for PlatformError;
impl From<crate::EngineError> for PlatformError;
// src/platform/flows.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowKind {
    Registration,
    TopUp,
    Withdraw,
    NameRegistration,
    ProfileEdit,
    ContactRequest,
    Accept,
    AcceptAndPay,
    PrivateDetails,
    EnableDashPayKeys,
    ContactPayment,
    Voting,
    MasternodeRegistration,
    KeyChange,
    SharedMasternode,
    Dissolution,
    Proposal,
    PlatformAddressMove,
    PlatformAddressSend,
    Shield,
    PlatformAddressFund,
    ShieldedSpend,
    ShieldDrain,
    MasternodeWithdraw,
    ContactPayFromBalance,
    MarketplaceTrade,
    TokenTransfer,
    AppConnect,
    AppDisconnect,
    AppSign,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPurpose {
    Funding,
    Credits,
    Spend,
    Crypto,
    Masternode,
    Voting,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevokeCause {
    Lock,
    Close,
    PassphraseChange,
    WalletRemoved,
    WalletClosed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRequest {
    pub max_duffs: u64,
    pub max_credits: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantAction {
    SendRequest,
    AcceptRequest,
    RegisterName { label: String },
    UpdateProfile,
    PublishPrivateDetails,
    EnableDashPayKeys,
    MarketplaceWrite,
    MarketplacePurchase { price: u64 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchState {
    WillBeSent,
    MaybeSent,
    Sent,
    NotSent,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingDispatch {
    Broadcast,
    Queued,
    Preparing,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchResolved {
    pub wallet_id: String,
    pub artifact: String,
    pub resolution: DispatchResolution,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchResolution {
    Sent,
    NotSent,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseView {
    pub id: String,
    pub wallet_id: String,
    pub flow: FlowKind,
    pub state: LeaseStateView,
    pub own_key: bool,
    pub key_expires_in_secs: Option<u64>,
    pub funds_committed: bool,
    pub budgets: Vec<BudgetView>,
    pub in_flight: u32,
    pub call_running: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LeaseStateView {
    Active,
    AwaitingProof,
    Parked { reason: ParkReason },
    NeedsGrant,
    Revoked { cause: RevokeCause },
    Ended,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParkReason {
    ProofWaiting,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetView {
    pub purpose: BudgetPurpose,
    pub ceiling: u64,
    pub spent: u64,
}
impl NetworkSession {
    pub async fn begin_flow(self: &Arc<Self>, wallet_id: WalletId, flow: FlowKind, grants: Vec<String>, source: Option<PaymentSource>) -> Result<String, PlatformError>;
    pub fn end_flow(&self, lease: String) -> Result<(), PlatformError>;
    pub fn leases(&self) -> Result<Vec<LeaseView>, PlatformError>;
}
impl DashPay {
    pub async fn grant_request(&self, identity: String, action: GrantAction) -> Result<GrantRequest, PlatformError>;
    pub async fn dispatch_status(&self, artifact: String) -> Result<Option<DispatchState>, PlatformError>;
}
// src/platform/identity.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentitySummary {
    pub identity: String,
    pub index: u32,
    pub names: Vec<String>,
    pub main_name: Option<String>,
    pub names_updating: bool,
    pub names_check: Option<NamesCheck>,
    pub is_main: bool,
    pub balance: Option<u64>,
    pub balance_as_of: Option<u64>,
    pub balance_stale: bool,
    pub credit_level: Option<CreditLevel>,
    pub has_dashpay_keys: bool,
    pub profile: Option<Profile>,
    pub unverified: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamesCheck {
    Pending,
    Failed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityDetail {
    pub summary: IdentitySummary,
    pub revision: Option<u64>,
    pub public_keys: Vec<IdentityKeyInfo>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityKeyInfo {
    pub id: u32,
    pub purpose: KeyPurpose,
    pub security_level: SecurityLevel,
    pub key_type: KeyType,
    pub public_key: String,
    pub read_only: bool,
    pub disabled_at: Option<u64>,
    pub contract_bound: Option<String>,
    pub contract_bound_document_type: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityRefresh {
    pub identity: String,
    pub failure_code: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundIdentity {
    pub identity: String,
    pub found_by: FoundBy,
    pub names: Vec<String>,
    pub balance: Option<u64>,
    pub revision: Option<u64>,
    pub public_keys: Vec<IdentityKeyInfo>,
    pub own: bool,
    pub unverified: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FoundBy {
    Id,
    Name { label: String },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyPurpose {
    Authentication,
    Encryption,
    Decryption,
    Transfer,
    System,
    Voting,
    Owner,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityLevel {
    Master,
    Critical,
    High,
    Medium,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyType {
    EcdsaSecp256k1,
    Bls12381,
    EcdsaHash160,
    Bip13ScriptHash,
    EddsaHash160,
}
impl DashPay {
    pub fn identities(&self) -> Result<Vec<IdentitySummary>, PlatformError>;
    pub async fn set_main_identity(&self, identity: String) -> Result<(), PlatformError>;
    pub async fn identity_detail(&self, identity: String) -> Result<IdentityDetail, PlatformError>;
    pub async fn refresh_identity(&self, identity: String) -> Result<IdentityDetail, PlatformError>;
    pub async fn refresh_identities(&self) -> Result<Vec<IdentityRefresh>, PlatformError>;
    pub async fn find_identity(&self, query: String) -> Result<Option<FoundIdentity>, PlatformError>;
    pub async fn refresh_balance(&self, identity: String) -> Result<Option<u64>, PlatformError>;
    pub async fn discover_identities(&self, grant: String) -> Result<u32, PlatformError>;
}
// src/platform/incoming.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseIntent {
    pub provider: String,
    pub order: String,
    pub duffs: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseMove {
    pub id: String,
    pub address: String,
    pub at: u64,
    pub duffs: u64,
    pub brings: u64,
    pub arriving: bool,
    pub maybe_paid: bool,
}
impl From<PurchaseIntent> for MovePurchase;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pool {
    Core,
    Shielded,
    Platform,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingTransfer {
    pub id: String,
    pub from: Pool,
    pub to: Pool,
    pub credits: u64,
    pub duffs: u64,
    pub since: u64,
}
impl DashPay {
    pub async fn incoming_transfers(&self) -> Result<Vec<IncomingTransfer>, CreditsError>;
    pub async fn purchase_moves(&self, provider: String, order: String) -> Result<Vec<PurchaseMove>, CreditsError>;
}
impl Drop for PurchaseSlot<'_>;
// src/platform/invitations.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InvitationStatus {
    Valid { inviter: Option<Counterparty>, funding_duffs: u64, contested_allowed: bool, expires_at: Option<u64> },
    Claimed,
    Invalid { reason: InvitationInvalidReason },
    Expired,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvitationInvalidReason {
    Malformed,
    WrongNetwork,
    AssetLockNotFound,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StashedLinkKind {
    Payment,
    Contact,
    Invitation,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashedLink {
    pub id: String,
    pub kind: StashedLinkKind,
    pub stashed_at: u64,
    pub expires_at: u64,
}
#[derive(Debug)]
pub enum TakenLink {
    Link(BearerSecret),
    Invitation,
}
impl From<VaultKind> for StashedLinkKind;
impl From<StashedLinkKind> for VaultKind;
impl From<StashedLinkMeta> for StashedLink;
impl NetworkSession {
    pub async fn stash_link(self: &Arc<Self>, link: BearerSecret) -> Result<StashedLink, PlatformError>;
    pub async fn stashed_links(self: &Arc<Self>) -> Result<Vec<StashedLink>, PlatformError>;
    pub async fn take_stashed_link(self: &Arc<Self>, link_id: String) -> Result<Option<TakenLink>, PlatformError>;
    pub async fn forget_stashed_link(self: &Arc<Self>, link_id: String) -> Result<(), PlatformError>;
    pub async fn stash_invitation(self: &Arc<Self>, link: BearerSecret) -> Result<String, InvitationError>;
    pub async fn invitation_status(self: &Arc<Self>, link_id: String) -> Result<InvitationStatus, InvitationError>;
    pub async fn pending_invitations(self: &Arc<Self>) -> Result<Vec<String>, InvitationError>;
    pub async fn forget_invitation(self: &Arc<Self>, link_id: String) -> Result<(), InvitationError>;
}
impl InvitationNet for SdkInvitations;
// src/platform/marketplace.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceName {
    pub document_id: String,
    pub label: String,
    pub normalized_label: String,
    pub owner_id: String,
    pub price: Option<Credits>,
    pub created_at_ms: Option<u64>,
    pub updated_at_ms: Option<u64>,
    pub transferred_at_ms: Option<u64>,
}
impl From<DpnsDomainState> for MarketplaceName;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceHistoryEvent {
    pub kind: MarketplaceHistoryKind,
    pub at_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceHistoryKind {
    Registered,
    PriceSet { price: Credits },
    Purchased { price: Credits, seller: String, buyer: String },
    Transferred { from: String, to: String },
}
impl From<DpnsNameHistoryEvent> for MarketplaceHistoryEvent;
impl DashPay {
    pub async fn refresh_usernames(&self, identity: String) -> Result<(), NameError>;
    pub async fn search_marketplace_names(&self, prefix: String, limit: u32, start_after: Option<String>) -> Result<Vec<MarketplaceName>, NameError>;
    pub async fn marketplace_name_state(&self, name: String) -> Result<Option<MarketplaceName>, NameError>;
    pub async fn marketplace_name_history(&self, name: String) -> Result<Vec<MarketplaceHistoryEvent>, NameError>;
    pub async fn set_name_price(&self, identity: String, name: String, price: Credits, grant: String) -> Result<MarketplaceName, NameError>;
    pub async fn delist_name(&self, identity: String, name: String, grant: String) -> Result<MarketplaceName, NameError>;
    pub async fn purchase_name(&self, identity: String, name: String, expected_price: Credits, grant: String) -> Result<MarketplaceName, NameError>;
    pub async fn transfer_name(&self, identity: String, name: String, recipient: String, grant: String) -> Result<MarketplaceName, NameError>;
}
// src/platform/names.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsernameCheck {
    pub valid: bool,
    pub normalized: String,
    pub contested: bool,
    pub rules: Vec<UsernameRuleCheck>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsernameRuleCheck {
    pub rule: UsernameRule,
    pub passed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsernameRule {
    MinLength,
    MaxLength,
    AllowedCharacters,
    NoEdgeHyphen,
    NoDoubleHyphen,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NameAvailability {
    Invalid { rules: Vec<UsernameRule> },
    Available { contested: bool, vote_poll_ms: Option<u64> },
    Taken { owner: Option<String> },
    ContestOpen { ends_at: Option<u64>, contenders: u32, joinable: Option<bool> },
    Locked,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NameOutcome {
    Registered,
    ContestStarted { ends_at: Option<u64> },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContestStatus {
    pub label: String,
    pub state: ContestState,
    pub ends_at: Option<u64>,
    pub contenders: Vec<ContestContender>,
    pub lock_votes: Option<u32>,
    pub abstain_votes: Option<u32>,
    pub temporary_name: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContestState {
    Open,
    Won,
    Lost { winner: Option<String> },
    Locked,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContestContender {
    pub identity: String,
    pub votes: Option<u32>,
    pub is_self: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserHit {
    pub identity: String,
    pub username: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub relation: Relation,
    pub unverified: bool,
}
pub fn check_username(label: &str) -> Result<UsernameCheck, NameError>;
impl DashPay {
    pub async fn name_availability(&self, label: String) -> Result<NameAvailability, NameError>;
    pub async fn register_name(&self, identity: String, label: String, grant: String) -> Result<NameOutcome, NameError>;
    pub async fn set_main_name(&self, identity: String, label: Option<String>) -> Result<(), NameError>;
    pub async fn main_name(&self, identity: String) -> Result<Option<String>, NameError>;
    pub async fn contest_status(&self, identity: String, label: String) -> Result<ContestStatus, NameError>;
    pub async fn search_users(&self, prefix: String, limit: u32) -> Result<Vec<UserHit>, NameError>;
    pub async fn resolve_user(&self, username: String) -> Result<Option<UserHit>, NameError>;
}
// src/platform/notifications.rs
pub const MAX_NEWS: usize;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventPage {
    pub pending: Vec<ContactSummary>,
    pub new: Vec<DashPayEvent>,
    pub earlier: Vec<DashPayEvent>,
    pub next_cursor: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashPayEvent {
    pub id: u64,
    pub kind: EventKind,
    pub contact: Option<String>,
    pub reference: Option<String>,
    pub at: u64,
    pub read_at: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    UsernameRegistered,
    ContestWon,
    ContestLost,
    ContestLocked,
    RequestReceived,
    RequestAccepted,
    ContactEstablished,
    PaymentReceived,
}
impl DashPay {
    pub async fn events(&self, identity: String, cursor: Option<u64>, limit: u32) -> Result<EventPage, PlatformError>;
    pub fn unread_count(&self, identity: String) -> Result<u32, PlatformError>;
    pub async fn mark_read(&self, identity: String, up_to: u64) -> Result<(), PlatformError>;
}
// src/platform/old_identity.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldIdentityCheck {
    NotAKey,
    WrongNetwork,
    NoIdentity,
    SameIdentity,
    MasterKey { identity: String },
    KeyCannotSign { identity: String },
    NoUsernames { identity: String },
    Ready { identity: String, names: Vec<String> },
}
impl std::fmt::Debug for RawKey;
impl Signer<IdentityPublicKey> for RawKey;
impl OldIdentityNet for SdkNet;
impl DashPay {
    pub async fn old_identity_check(&self, identity: String, key: BearerSecret) -> Result<OldIdentityCheck, NameError>;
    pub async fn old_identity_transfer(&self, identity: String, from: String, name: String, key: BearerSecret) -> Result<(), NameError>;
}
// src/platform/payment_sync.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovePurpose {
    Payment,
    Own,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveFor {
    Purchase(PurchaseIntent),
    Payment,
    Own(ReviewedMove),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewedMove {
    pub total_credits: u64,
    pub expected_duffs: Option<u64>,
    pub transitions: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentSync {
    Ready,
    Starting,
    Checking,
    Stopped,
    Rescanning,
    RescanInterrupted,
    RescanFirst,
    OnHold,
}
impl PaymentSync {
    pub fn as_str(self) -> &'static str;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    Draft(u64),
    Route([u8 ; 32]),
}
impl Waiting {
    pub fn route(wallet: WalletId, id: &str) -> Self;
}
impl NetworkSession {
    pub async fn payment_sync(&self, wallet: WalletId) -> Result<PaymentSync, EngineError>;
    pub async fn payment_waits(&self, wallet: WalletId, what: Waiting) -> Result<(), PlatformError>;
    pub fn payment_waits_no_more(&self, what: Waiting);
    pub fn no_draft_waits(&self);
    pub fn payment_is_waiting(&self) -> bool;
    pub async fn hold_sync(self: &Arc<Self>, busy: impl Fn() -> bool + Send + 'static) -> Result<bool, EngineError>;
    pub fn set_sync_on_hold(&self, on: bool);
}
impl Drop for MoveSlot<'_>;
impl Drop for Broadcasting<'_>;
// src/platform/payments.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentLock {
    pub txid: String,
    pub since: u64,
    pub source: PaymentSource,
    pub reference: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentSource {
    Core,
    Shielded,
    Platform,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPayQuote {
    pub source: PaymentSource,
    pub credits: u64,
    pub expected_duffs: u64,
    pub fee_credits: u64,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayoutState {
    Pending,
    Sent,
    NotSent,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPayOutcome {
    pub reference: String,
    pub state: PayoutState,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockResolution {
    Sent,
    NotSent,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityFilter {
    All,
    Sent,
    Received,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityPage {
    pub items: Vec<ActivityItem>,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityItem {
    pub txid: String,
    pub direction: ActivityDirection,
    pub amount: u64,
    pub height: Option<u32>,
    pub timestamp: Option<u64>,
    pub source: PaymentSource,
    pub reference: String,
    pub core_txid: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityDirection {
    Sent,
    Received,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counterparty {
    pub identity: String,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}
impl DashPay {
    pub fn payment_lock(&self, identity: String, contact: String) -> Result<Option<PaymentLock>, ContactError>;
    pub async fn resolve_payment_lock(&self, identity: String, contact: String) -> Result<LockResolution, ContactError>;
    pub async fn contact_activity(&self, identity: String, contact: String, cursor: Option<String>, f: ActivityFilter) -> Result<ActivityPage, ContactError>;
    pub async fn contact_pay_quote(&self, identity: String, contact: String, credits: u64, source: PaymentSource) -> Result<ContactPayQuote, ContactError>;
    pub async fn contact_pay(&self, identity: String, contact: String, credits: u64, source: PaymentSource, note: Option<String>, grant: String, confirm_unrecorded: bool, payee: Option<KnownPayee>, accept_earlier: Vec<String>) -> Result<ContactPayOutcome, ContactError>;
    pub fn frequent_contacts(&self, identity: String, limit: u32) -> Result<Vec<ContactSummary>, ContactError>;
}
// src/platform/platform_addresses.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAddressBalance {
    pub credits: u64,
    pub movable_credits: u64,
    pub duffs: u64,
    pub addresses: Vec<PlatformAddressRow>,
    pub synced_at: Option<u64>,
    pub syncing: bool,
    pub #[serde(default)] sends_active: bool,
    pub #[serde(default)] sends_off: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAddressRow {
    pub address: String,
    pub credits: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformActivityKind {
    Incoming,
    Outgoing,
    MoveToCore,
    Send,
    FromCore,
    ToIdentity,
    ContactPayment,
    FromShielded,
    Recovered,
    RegistrationRefund,
    ToShielded,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformActivityState {
    Done,
    Pending,
    Failed,
    Replaced,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformActivity {
    pub id: String,
    pub kind: PlatformActivityKind,
    pub state: PlatformActivityState,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] pending_dispatch: Option<PendingDispatch>,
    pub credits: u64,
    pub address: Option<String>,
    pub to: Option<String>,
    pub expected_duffs: Option<u64>,
    pub fee_credits: Option<u64>,
    pub at: u64,
    pub #[serde(default)] may_land: bool,
    pub #[serde(default)] estimated: bool,
    pub #[serde(default)] contact: Option<super::payments::Counterparty>,
    pub #[serde(default)] unattributed: bool,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] cancels: Option<String>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] top_up: Option<TopUpIntent>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpIntent {
    pub identity: String,
    pub credits: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveToCoreQuote {
    pub credits: u64,
    pub fee_credits: u64,
    pub withdrawal_credits: u64,
    pub expected_duffs: u64,
    pub to: String,
    pub grant: GrantRequest,
    pub #[serde(default)] exit_of: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveToCoreOutcome {
    pub id: String,
    pub credits: u64,
    pub expected_duffs: Option<u64>,
    pub to: Option<String>,
    pub state: PlatformActivityState,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] pending_dispatch: Option<PendingDispatch>,
    pub fee_credits: Option<u64>,
    pub unattributed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipientProblem {
    Core,
    Shielded,
    Network,
    Own,
    Malformed,
}
impl RecipientProblem {
    pub fn as_str(self) -> &'static str;
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformReceiveAddress {
    pub address: String,
    pub index: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSendQuote {
    pub credits: u64,
    pub amount_credits: u64,
    pub fee_credits: u64,
    pub fee_source_credits: Option<u64>,
    pub fee_source: Option<String>,
    pub fee_from_amount: bool,
    pub to: String,
    pub grant: GrantRequest,
    pub operation: String,
    pub retry_of: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCancelQuote {
    pub of: String,
    pub credits: u64,
    pub fee_credits: u64,
    pub to: String,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSendOutcome {
    pub id: String,
    pub credits: u64,
    pub amount_credits: u64,
    pub fee_from_amount: bool,
    pub to: Option<String>,
    pub state: PlatformActivityState,
    pub may_land: bool,
    pub fee_credits: Option<u64>,
    pub estimated: bool,
    pub unattributed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformShieldQuote {
    pub credits: u64,
    pub pool_fee_credits: u64,
    pub fee_reserve_credits: u64,
    pub debit_credits: u64,
    pub inputs: Vec<PlatformAddressRow>,
    pub grant: GrantRequest,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformShieldOutcome {
    pub id: String,
    pub credits: u64,
    pub fee_credits: Option<u64>,
    pub state: PlatformActivityState,
    pub may_land: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformFundQuote {
    pub duffs: u64,
    pub fee_duffs: u64,
    pub total_duffs: u64,
    pub fee_credits: u64,
    pub credits: u64,
    pub to: String,
    pub grant: GrantRequest,
    pub max: Option<super::credits::CoreMax>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlatformFundState {
    Applied { credits: u64 },
    ProofWaiting,
    NotApplied { error: String },
    ConsumptionUnknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformFundOutcome {
    pub txid: String,
    pub state: PlatformFundState,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] pending_dispatch: Option<PendingDispatch>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPlatformFund {
    pub txid: String,
    pub duffs: u64,
    pub proved: bool,
    pub consumption_unknown: bool,
    pub state: UnfinishedState,
}
impl DashPay {
    pub async fn platform_addresses(&self) -> Result<PlatformAddressBalance, CreditsError>;
    pub async fn platform_activity(&self) -> Result<Vec<PlatformActivity>, CreditsError>;
    pub async fn sync_platform_addresses(&self) -> Result<PlatformAddressBalance, CreditsError>;
    pub async fn move_to_core_quote(&self, amount: WithdrawAmount) -> Result<MoveToCoreQuote, CreditsError>;
    pub async fn move_to_core(&self, amount: WithdrawAmount, to: String, exit_of: Option<String>, grant: String, progress_id: Option<u32>, purpose: super::MovePurpose) -> Result<MoveToCoreOutcome, CreditsError>;
    pub async fn platform_cancel_quote(&self, of: String) -> Result<PlatformCancelQuote, CreditsError>;
    pub async fn platform_cancel(&self, of: String, to: String, grant: String) -> Result<PlatformSendOutcome, CreditsError>;
    pub async fn platform_receive_address(&self) -> Result<PlatformReceiveAddress, CreditsError>;
    pub async fn platform_send_quote(&self, to: String, amount: WithdrawAmount, retry_of: Option<String>) -> Result<PlatformSendQuote, CreditsError>;
    pub async fn platform_send_grant(&self, operation: String) -> Result<GrantRequest, CreditsError>;
    pub async fn platform_send_bind(&self, operation: String, grant: String) -> Result<Option<String>, CreditsError>;
    pub async fn platform_send(&self, operation: String, grant: String, tip: Option<TipBinding>, payee: Option<KnownPayee>, accept_earlier: Vec<String>) -> Result<PlatformSendOutcome, CreditsError>;
    pub async fn platform_shield_quote(&self, amount: WithdrawAmount) -> Result<PlatformShieldQuote, CreditsError>;
    pub async fn platform_shield(&self, amount: WithdrawAmount, grant: String, progress_id: Option<u32>) -> Result<PlatformShieldOutcome, CreditsError>;
    pub async fn platform_fund_quote(&self, amount: FundAmount) -> Result<PlatformFundQuote, CreditsError>;
    pub async fn platform_fund(&self, amount: FundAmount, grant: String, progress_id: Option<u32>) -> Result<PlatformFundOutcome, CreditsError>;
    pub async fn pending_platform_funds(&self) -> Result<Vec<PendingPlatformFund>, CreditsError>;
    pub async fn resume_platform_fund(&self, txid: String, grant: String, progress_id: Option<u32>) -> Result<PlatformFundOutcome, CreditsError>;
}
// src/platform/profile.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar_url: Option<String>,
    pub avatar_hash: Option<String>,
    pub avatar_fingerprint: Option<String>,
    pub updated_at: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileLimits {
    pub display_name_max: u32,
    pub public_message_max: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileField {
    DisplayName,
    PublicMessage,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEdit {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar: AvatarChange,
    pub baseline: Option<ProfileBaseline>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBaseline {
    pub profile: Option<Profile>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AvatarChange {
    Keep,
    Remove,
    Set { candidate: String },
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AvatarSource {
    File { #[serde(with = "base64_bytes")] bytes: Vec<u8>, crop: Option<CropRect> },
    Url { url: String },
    Gravatar { email: String },
}
impl std::fmt::Debug for AvatarSource;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarCandidate {
    pub id: String,
    pub preview: AvatarImage,
    pub url: Option<String>,
    pub needs_upload: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarSize {
    Small,
    Large,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarImage {
    pub #[serde(with = "base64_bytes")] png: Vec<u8>,
    pub size: AvatarSize,
}
impl DashPay {
    pub fn profile(&self, identity: String) -> Result<Option<Profile>, PlatformError>;
    pub fn profile_limits(&self) -> Result<ProfileLimits, PlatformError>;
    pub async fn update_profile(&self, identity: String, edit: ProfileEdit, grant: String) -> Result<(), PlatformError>;
}
impl DashPay {
    pub async fn prepare_avatar(&self, src: AvatarSource) -> Result<AvatarCandidate, AvatarError>;
    pub fn avatar_upload_available(&self) -> Result<bool, AvatarError>;
    pub async fn upload_avatar(&self, candidate: String) -> Result<String, AvatarError>;
    pub async fn avatar(&self, identity: String, size: AvatarSize) -> Result<Option<AvatarImage>, AvatarError>;
}
impl NetworkSession {
    pub fn load_contact_pictures(&self) -> Result<bool, PlatformError>;
    pub async fn set_load_contact_pictures(&self, on: bool) -> Result<(), PlatformError>;
}
// src/platform/registration.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationRequest {
    pub #[serde(default)] identity_only: bool,
    pub label: String,
    pub temporary_label: Option<String>,
    pub funding: RegistrationFunding,
    pub initial_profile: Option<InitialProfile>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialProfile {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar_candidate: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RegistrationFunding {
    CoreBalance,
    Invitation { link_id: String, request_inviter: bool },
    ExistingIdentity { identity: String },
    FaucetAssetLock { key: String, proof: String },
    Shielded { denomination: u64 },
    PlatformAddresses { funding_credits: u64, fee_reserve_credits: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformRegistrationQuote {
    pub funding_credits: u64,
    pub fee_credits: u64,
    pub fee_reserve_credits: u64,
    pub debit_credits: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedReadiness {
    pub denomination: Option<u64>,
    pub checks: Vec<ShieldedCheckState>,
    pub ready_at: Option<u64>,
    pub pool_notes: Option<u64>,
    pub pool_required: u64,
    pub change: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedCheckState {
    pub check: ShieldedCheck,
    pub ready: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedCheck {
    PoolActive,
    FeatureOn,
    Denomination,
    Balance,
    NoUnsettledSpend,
    Synced,
    Rested,
    PoolSize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaucetLockKey {
    pub key: String,
    pub public_key: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationQuote {
    pub contested: bool,
    pub lock_duffs: u64,
    pub fee_duffs: u64,
    pub total_duffs: u64,
    pub remaining_credits: u64,
    pub writes_credits: u64,
    pub available_duffs: u64,
    pub too_many_coins: bool,
    pub grant: GrantRequest,
    pub readiness: Option<ShieldedReadiness>,
    pub platform: Option<PlatformRegistrationQuote>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationStatus {
    pub draft: String,
    pub identity_only: bool,
    pub phase: RegistrationPhase,
    pub label: String,
    pub temporary_label: Option<String>,
    pub identity: Option<String>,
    pub txid: Option<String>,
    pub waiting: Option<RegistrationWait>,
    pub holds_key: bool,
    pub running: bool,
    pub funds_committed: bool,
    pub contest_ends_at: Option<u64>,
    pub failure: Option<RegistrationFailure>,
    pub name_failure: Option<String>,
    pub profile_failure: Option<String>,
    pub temporary_name_outcome: Option<String>,
    pub invitation: Option<RegistrationInvitation>,
    pub from_platform: bool,
    pub from_shielded: bool,
    pub created_at: u64,
    pub updated_at: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationInvitation {
    pub link_id: String,
    pub inviter: Option<String>,
    pub request_failure: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationPhase {
    Draft,
    KeysPrepared,
    FundingSent,
    ProofWaiting,
    IdentityRegistered,
    NameRequested,
    NameRegistered,
    Contested,
    ProfileCreated,
    Done,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationWait {
    Unlock,
    Authorize,
    Sync,
    InstantSend,
    ChainLock,
    Network,
    FundingUnknown,
    NeedsFinish,
    Startup,
    PaymentUnknown,
    PaymentHeld,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationFailure {
    pub phase: RegistrationPhase,
    pub code: String,
    pub retryable: bool,
    pub needed: Option<u64>,
    pub available: Option<u64>,
    pub held: Option<u64>,
    pub held_reason: Option<super::credits::MaxHeldReason>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishReport {
    pub resumed: u32,
    pub completed: u32,
    pub still_pending: u32,
    pub already_used: u32,
    pub by_kind: Vec<TransfersReport>,
    pub unread: Vec<LockKindId>,
}
impl DashPay {
    pub async fn registration_quote(&self, req: RegistrationRequest) -> Result<RegistrationQuote, RegistrationError>;
    pub async fn registration_resume_grant(&self, draft: String) -> Result<GrantRequest, RegistrationError>;
    pub async fn start_registration(&self, req: RegistrationRequest, grant: String) -> Result<String, RegistrationError>;
    pub async fn start_registration_past_unknown_funding(&self, req: RegistrationRequest, grant: String, past: Vec<String>) -> Result<String, RegistrationError>;
    pub async fn registrations(&self) -> Result<Vec<RegistrationStatus>, RegistrationError>;
    pub async fn resume_registration(&self, draft: String, grant: Option<String>) -> Result<(), RegistrationError>;
    pub async fn discard_registration(&self, draft: String) -> Result<(), RegistrationError>;
    pub async fn finish_asset_locks(&self, grant: String) -> Result<FinishReport, RegistrationError>;
    pub async fn prepare_faucet_lock(&self, grant: String) -> Result<FaucetLockKey, RegistrationError>;
}
// src/platform/shielded.rs
pub const SHIELDED_ACTIVATION_VERSION: u32;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedStatus {
    pub active: bool,
    pub protocol_version: u32,
    pub activation_version: u32,
    pub ready: bool,
    pub balance: u64,
    pub unseen: Option<u64>,
    pub pending: u64,
    pub pending_shields: Vec<PendingShield>,
    pub unresolved_spends: Vec<UnresolvedSpend>,
    pub held_spends: Vec<HeldSpend>,
    pub held: u64,
    pub unrecorded_spends: Vec<UnrecordedSpend>,
    pub synced_index: Option<u64>,
    pub last_sync_at: Option<u64>,
    pub syncing: bool,
    pub prover_ready: bool,
    pub spends_available: bool,
    pub account: Option<ShieldedAccount>,
    pub scan: Option<ShieldedScanProgress>,
    pub last_pass_failed: bool,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] last_pass_failure_reason: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedAccount {
    Bound,
    Binding,
    Locked,
    MixingOnly,
    WatchOnly,
}
impl ShieldedAccount {
    pub fn is_bound(self) -> bool;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedScanProgress {
    pub checked: u64,
    pub total: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSyncInfo {
    pub active: bool,
    pub account: Option<ShieldedAccount>,
    pub established: bool,
    pub used: Option<bool>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] looked_before: Option<bool>,
    pub syncing: bool,
    pub scan: Option<ShieldedScanProgress>,
    pub last_pass_failed: bool,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] last_pass_failure_reason: Option<String>,
    pub spends_available: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedAddress {
    pub address: String,
    pub account: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedFundraising {
    pub address: String,
    pub account: u32,
    pub diversifier_index: u32,
    pub received_notes: Option<u32>,
}
pub struct ShieldedViewingKey {
    pub key: Zeroizing<String>,
}
impl std::fmt::Debug for ShieldedViewingKey;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldQuote {
    pub #[serde(default, skip_serializing_if = "Option::is_none")] payment_plan: Option<[u8 ; 32]>,
    pub duffs: u64,
    pub fee_duffs: u64,
    pub total_duffs: u64,
    pub pool_fee_credits: u64,
    pub credits: u64,
    pub grant: GrantRequest,
    pub max: Option<CoreMax>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixedShieldQuote {
    pub inputs: u32,
    pub total_duffs: u64,
    pub fee_duffs: u64,
    pub duffs: u64,
    pub pool_fee_credits: u64,
    pub credits: u64,
    pub fully_mixed_duffs: u64,
    pub not_fully_mixed_duffs: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShieldState {
    Applied { balance: u64 },
    ProofWaiting,
    NotApplied { error: String },
    ConsumptionUnknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldOutcome {
    pub txid: String,
    pub state: ShieldState,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] pending_dispatch: Option<PendingDispatch>,
    pub #[serde(default)] used_before: bool,
}
#[derive(Debug)]
pub struct StuckShieldFunding {
    pub step: String,
    pub state: DispatchState,
    pub repair: Result<ShieldRepairCost, EngineError>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldRepairCost {
    pub mixed: bool,
    pub inputs: u32,
    pub total_duffs: u64,
    pub fee_duffs: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingShield {
    pub #[serde(default, skip_serializing_if = "Option::is_none")] payment_plan: Option<[u8 ; 32]>,
    pub #[serde(default)] recipient_unavailable: bool,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] recipient: Option<String>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] recipient_user: Option<Counterparty>,
    pub txid: String,
    pub duffs: u64,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] delivers: Option<u64>,
    pub proved: bool,
    pub #[serde(default)] pending_dispatch: PendingDispatch,
    pub consumption_unknown: bool,
    pub #[serde(default)] used: bool,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] said: Option<PaymentAnswer>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] paid_since: Option<PaidSince>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidSince {
    pub made_at: u64,
    pub count: u64,
    pub last: Option<LaterPayment>,
    pub unnamed: bool,
}
#[derive(Clone, PartialEq, Eq)]
pub struct FinishReview {
    pub txid: String,
    pub delivers: Option<u64>,
    pub paid_since: Option<PaidSince>,
    pub payment_plan: [u8 ; 32],
}
impl std::fmt::Debug for FinishReview;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaterPayment {
    pub duffs: Option<u64>,
    pub at: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldPayee {
    pub identity: String,
    pub username: Option<String>,
    pub #[serde(skip)] dash: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShieldedSendOptions {
    pub confirm_unrecorded: bool,
    pub tip: Option<ShieldPayee>,
    pub invoice: Option<ShieldedInvoice>,
    pub accept_earlier: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierPayment {
    pub txid: String,
    pub duffs: Option<u64>,
    pub state: EarlierState,
    pub from: PaidFrom,
    pub unsure: bool,
    pub abandoned: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaidFrom {
    Dash,
    Shielded,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EarlierState {
    Finish,
    Syncing,
    Warn,
    Unconfirmed,
    Unchecked,
    Arrived,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentAnswer {
    pub arrived: bool,
    pub at: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaymentArrival {
    Shown,
    Said,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedInvoice {
    pub key: [u8 ; 32],
    pub deadline: tokio::time::Instant,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSpendQuote {
    pub credits: u64,
    pub fee_credits: u64,
    pub total_credits: u64,
    pub expected_duffs: Option<u64>,
    pub grant: GrantRequest,
    pub transitions: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedSpendState {
    Done,
    Pending,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedSpend {
    pub activity_id: String,
    pub transition: String,
    pub attempts: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedStoreClosed {
    NoUpgradeCopy,
    InUse,
    Damaged,
    Failed,
}
impl ShieldedStoreClosed {
    pub fn as_str(self) -> &'static str;
}
impl std::fmt::Display for ShieldedStoreClosed;
impl From<&dw_shielded_drain::ShieldedDrainError> for ShieldedStoreClosed;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSpend {
    pub activity_id: String,
    pub transition: String,
    pub credits: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedSyncWait {
    Account,
    Tree,
    Journal,
    Core,
    Startup,
}
impl ShieldedSyncWait {
    pub fn as_str(self) -> &'static str;
}
impl std::fmt::Display for ShieldedSyncWait;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnrecordedSpend {
    pub activity_id: String,
    pub since: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShieldedPendingReason {
    PoolTooSmall { notes: u64, required: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedSpendOutcome {
    pub credits: u64,
    pub balance: u64,
    pub to: String,
    pub state: ShieldedSpendState,
    pub unresolved: Option<UnresolvedSpend>,
    pub pending_reason: Option<ShieldedPendingReason>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnshieldToPlatformOutcome {
    pub credits: u64,
    pub balance: u64,
    pub to: String,
    pub state: ShieldedSpendState,
    pub unresolved: Option<UnresolvedSpend>,
    pub pending_reason: Option<ShieldedPendingReason>,
    pub record: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedActivityKind {
    Shield,
    ShieldFromCore,
    Received,
    Sent,
    Unshield,
    Withdrawal,
    IdentityCreate,
    IdentityTopUp,
    Spend,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedDirection {
    In,
    Out,
    SelfTransfer,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedActivityStatus {
    Pending,
    Confirmed,
    Failed,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldedActivity {
    pub id: String,
    pub kind: ShieldedActivityKind,
    pub direction: ShieldedDirection,
    pub credits: u64,
    pub fee_credits: Option<u64>,
    pub counterparty: Option<String>,
    pub memo: Option<String>,
    pub block_height: Option<u64>,
    pub status: ShieldedActivityStatus,
    pub created_at: Option<u64>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] contact: Option<Counterparty>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] refusal: Option<ShieldedRefusal>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] core_txid: Option<String>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] not_before: Option<u64>,
    pub #[serde(default, skip_serializing_if = "Option::is_none")] not_after: Option<u64>,
    pub #[serde(default, skip_serializing_if = "std::ops::Not::not")] paid_from_core: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldedRefusal {
    Held,
    Released,
}
impl DashPay {
    pub async fn shielded_status(&self) -> Result<ShieldedStatus, ShieldedError>;
    pub async fn shielded_sync(&self) -> Result<ShieldedStatus, ShieldedError>;
    pub async fn shielded_sync_info(&self) -> Result<ShieldedSyncInfo, ShieldedError>;
    pub async fn shielded_receive_address(&self) -> Result<ShieldedAddress, ShieldedError>;
    pub async fn shielded_fundraising(&self) -> Result<ShieldedFundraising, ShieldedError>;
    pub async fn reveal_shielded_viewing_key(&self, grant: String) -> Result<ShieldedViewingKey, ShieldedError>;
    pub async fn shielded_new_address(&self) -> Result<ShieldedAddress, ShieldedError>;
    pub async fn shield_quote(&self, amount: FundAmount) -> Result<ShieldQuote, ShieldedError>;
    pub async fn shield_payment_quote(&self, to: String, amount_duffs: u64, coins: Option<Vec<dashcore::OutPoint>>) -> Result<ShieldQuote, ShieldedError>;
    pub async fn shield_payment(&self, to: String, amount_duffs: u64, grant: String, coins: Option<Vec<dashcore::OutPoint>>, payee: Option<ShieldPayee>, accept_earlier: Vec<String>) -> Result<ShieldOutcome, ShieldedError>;
    pub async fn earlier_payments(&self, to: Option<String>, payee: Option<ShieldPayee>) -> Result<Vec<EarlierPayment>, ShieldedError>;
    pub async fn check_payee(&self, payee: KnownPayee, accept_earlier: Vec<String>) -> Result<(), ShieldedError>;
    pub async fn abandoned_payments(&self, to: Vec<String>, payee: Option<KnownPayee>) -> Result<Vec<AbandonedPayment>, ShieldedError>;
    pub async fn earlier_warned(&self, to: Option<String>, payee: Option<ShieldPayee>, txids: Vec<String>) -> Result<(), ShieldedError>;
    pub async fn answer_earlier_payment(&self, txid: String, arrived: bool) -> Result<PaymentArrival, ShieldedError>;
    pub async fn shield_from_core(&self, amount: FundAmount, grant: String, progress_id: Option<u32>) -> Result<ShieldOutcome, ShieldedError>;
    pub async fn shield_mixed_quote(&self) -> Result<MixedShieldQuote, ShieldedError>;
    pub async fn stuck_shield_fundings(&self) -> Result<Vec<StuckShieldFunding>, ShieldedError>;
    pub async fn shield_mixed_coins(&self, grant: String) -> Result<ShieldOutcome, ShieldedError>;
    pub async fn resume_shield(&self, txid: String, grant: String) -> Result<ShieldOutcome, ShieldedError>;
    pub async fn shielded_send_quote(&self, to: String, credits: u64) -> Result<ShieldedSpendQuote, ShieldedError>;
    pub async fn shielded_send(&self, to: String, credits: u64, memo: Option<String>, grant: String, options: ShieldedSendOptions, progress_id: Option<u32>) -> Result<ShieldedSpendOutcome, ShieldedError>;
    pub async fn unshield_quote(&self, credits: u64, to: Option<String>) -> Result<ShieldedSpendQuote, ShieldedError>;
    pub async fn unshield_to_core(&self, credits: u64, to: Option<String>, grant: String, confirm_unrecorded: bool, purpose: super::MovePurpose, progress_id: Option<u32>) -> Result<ShieldedSpendOutcome, ShieldedError>;
    pub async fn unshield_to_platform_quote(&self, credits: u64, to: Option<String>) -> Result<ShieldedSpendQuote, ShieldedError>;
    pub async fn unshield_to_platform(&self, credits: u64, to: Option<String>, grant: String, confirm_unrecorded: bool, progress_id: Option<u32>, top_up: Option<TopUpIntent>) -> Result<UnshieldToPlatformOutcome, ShieldedError>;
    pub async fn shielded_move_quote(&self, to: super::ShieldedMoveTo, credits: u64) -> Result<ShieldedSpendQuote, ShieldedError>;
    pub async fn shielded_most(&self, kind: super::ShieldedSpendKind) -> Result<super::ShieldedMost, ShieldedError>;
    pub async fn shielded_move(&self, to: super::ShieldedMoveTo, credits: u64, grant: String, confirm_unrecorded: bool, progress_id: Option<u32>, what: super::MoveFor) -> Result<super::ShieldedMoveOutcome, ShieldedError>;
    pub async fn shielded_move_finish(&self, id: String, grant: String, progress_id: Option<u32>) -> Result<super::ShieldedMoveOutcome, ShieldedError>;
    pub fn cancel_move_check(&self, progress_id: u32) -> Result<bool, ShieldedError>;
    pub async fn shielded_move_dismiss(&self, id: String) -> Result<super::ShieldedMoveView, ShieldedError>;
    pub async fn stop_purchase_moves(&self, provider: String, order: String) -> Result<(), ShieldedError>;
    pub async fn shielded_moves(&self) -> Result<Vec<super::ShieldedMoveView>, ShieldedError>;
    pub async fn shielded_history(&self, offset: u32, limit: u32) -> Result<Vec<ShieldedActivity>, ShieldedError>;
}
// src/platform/startup.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DashPayStatus {
    NoIdentity { reason: Option<NoIdentityReason> },
    Registering { draft: String },
    ContestPending { identity: String, label: String, ends_at: Option<u64>, vote_poll_ms: Option<u64>, others: Vec<OpenContest> },
    Ready { main: String },
    StartupIncomplete { startup: StartupStatus },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenContest {
    pub label: String,
    pub ends_at: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoIdentityReason {
    WatchOnly,
    WaitingForSync,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupStatus {
    NotRun,
    Starting,
    WaitingForNetwork,
    Ready,
    NoIdentity,
    PartialNoIdentity,
    DiscoveryFailed,
    PartialAccountsPending,
    SeedBindingUnverified,
    IdentityScanIncomplete,
    IdentityUnsettled,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashPaySyncStatus {
    pub startup: StartupStatus,
    pub last_pass: Option<SyncPassReport>,
    pub pending_contact_crypto: u32,
    pub contacts_paused: bool,
    pub loops: Vec<SyncLoopStatus>,
    pub quorum_source: QuorumSource,
    pub platform_enabled: bool,
    pub addresses: AddressSync,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressSync {
    Pending,
    Failed,
    Done,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPassReport {
    pub started_at: u64,
    pub finished_at: u64,
    pub new_requests: u32,
    pub new_contacts: u32,
    pub new_payments: u32,
    pub failure_code: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncLoopStatus {
    pub sync_loop: SyncLoop,
    pub running: bool,
    pub last_run_at: Option<u64>,
    pub next_run_at: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncLoop {
    IdentitySync,
    DashPaySync,
    DpnsSync,
    PlatformAddressSync,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuorumSource {
    Spv,
    TrustedFallback,
    Trusted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolCompatibility {
    pub network_version: Option<u32>,
    pub supported_version: u32,
}
impl NetworkSession {
    pub fn protocol_compatibility(&self) -> Result<ProtocolCompatibility, PlatformError>;
}
impl DashPay {
    pub fn status(&self) -> Result<DashPayStatus, PlatformError>;
    pub fn sync_status(&self) -> Result<DashPaySyncStatus, PlatformError>;
    pub async fn sync_now(&self) -> Result<SyncPassReport, PlatformError>;
}
// src/platform/takeover.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverCheck {
    NotAKey,
    WrongNetwork,
    NoIdentity,
    AlreadyHere { identity: String },
    LeftWallet { identity: String },
    NotMaster { identity: String },
    KeyOff { identity: String },
    TooManyKeys { identity: String },
    Ready { identity: String, names: Vec<String>, balance: u64, max_fee: u64, has_contacts: bool },
}
impl std::fmt::Debug for TakeoverSigner<'_, S>;
impl Signer<IdentityPublicKey> for TakeoverSigner<'_, S>;
impl TakeoverNet for SdkNet;
impl TakeoverWallet for SessionWallet;
impl DashPay {
    pub async fn takeover_check(&self, key: BearerSecret) -> Result<TakeoverCheck, RegistrationError>;
    pub async fn take_over_identity(&self, identity: String, key: BearerSecret, grant: String) -> Result<(), RegistrationError>;
}
// src/platform/tips.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipKind {
    Core,
    Platform,
    Shielded,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipAddresses {
    pub revision: String,
    pub core: Option<String>,
    pub platform: Option<String>,
    pub shielded: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipChange {
    pub revision: String,
    pub kind: TipKind,
    pub address: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TipBinding {
    pub identity: String,
    pub username: Option<String>,
}
impl DashPay {
    pub async fn tip_addresses(&self, identity: String, username: Option<String>) -> Result<TipAddresses, PlatformError>;
    pub async fn update_tip_address(&self, identity: String, change: TipChange, grant: String) -> Result<(), PlatformError>;
    pub async fn unowned_tip_addresses(&self, identity: String) -> Result<TipAddresses, PlatformError>;
    pub async fn replace_tip_addresses(&self, identity: String, changes: Vec<TipChange>, grant: String) -> Result<(), PlatformError>;
    pub async fn preview_tip_address(&self, identity: String, kind: TipKind) -> Result<String, ShieldedError>;
}
// src/platform/tokens.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Default,
    Added,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInfo {
    pub token_id: String,
    pub contract_id: String,
    pub position: u16,
    pub name: String,
    pub plural_name: String,
    pub decimals: u8,
    pub keeps_transfer_history: bool,
    pub has_shielded_pool: bool,
    pub transferable: bool,
    pub source: TokenSource,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenUnreadable {
    NotFound,
    Unverified,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBalance {
    pub token_id: String,
    pub source: TokenSource,
    pub token: Option<TokenInfo>,
    pub unreadable: Option<TokenUnreadable>,
    pub balance: Option<u64>,
    pub shielded_balance: Option<u64>,
    pub shielded_reserved: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenDirection {
    Received,
    Sent,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenTransfer {
    pub id: String,
    pub direction: TokenDirection,
    pub counterparty: String,
    pub amount: u64,
    pub created_at_ms: Option<u64>,
    pub public_note: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenHistory {
    pub token: TokenInfo,
    pub kept: bool,
    pub transfers: Vec<TokenTransfer>,
}
impl Drop for Adding<'_>;
impl DashPay {
    pub async fn token_balances(&self, identity: Option<String>) -> Result<Vec<TokenBalance>, PlatformError>;
    pub async fn token_history(&self, identity: String, token: String) -> Result<TokenHistory, PlatformError>;
    pub async fn add_token(&self, token: String, add: String) -> Result<TokenInfo, PlatformError>;
    pub async fn cancel_add_token(&self, token: String, add: String) -> Result<(), PlatformError>;
    pub async fn remove_token(&self, token: String) -> Result<(), PlatformError>;
    pub async fn shielded_token_quote(&self, token: String, amount: u64, recipient: String) -> Result<super::ShieldedSpendQuote, ShieldedError>;
    pub async fn shielded_token_transfer(&self, token: String, amount: u64, recipient: String, grant: String) -> Result<(), ShieldedError>;
    pub async fn token_transfer(&self, identity: String, token: String, amount: u64, recipient: String, note: Option<String>, grant: String) -> Result<Option<String>, PlatformError>;
}
// src/platform/unfinished.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockKindId {
    Shielded,
    PlatformAddress,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockOrigin {
    ThisDevice,
    Restored,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnfinishedState {
    Confirming,
    Ready,
    Checking,
    ReportedUsed,
    NotActive,
    Unsupported,
    TooSmall,
    Recoverable,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedLock {
    pub txid: String,
    pub vout: u32,
    pub kind: LockKindId,
    pub duffs: u64,
    pub origin: LockOrigin,
    pub state: UnfinishedState,
    pub remaining_credits: Option<u64>,
}
impl UnfinishedLock {
    pub fn shield_recovery_plan(&self) -> Option<[u8 ; 32]>;
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LockFinish {
    Applied,
    ReportedUsed,
    Checking,
    ProofWaiting,
    NotApplied { error: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RecoverQuote {
    Ready { credits: u64, fee_credits: u64 },
    TooSmall { credits: u64, fee_credits: u64 },
    Finished,
    NotApplied { error: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransfersReport {
    pub kind: LockKindId,
    pub resumed: u32,
    pub completed: u32,
    pub still_pending: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedTransfers {
    pub locks: Vec<UnfinishedLock>,
    pub complete: bool,
    pub unread: Vec<LockKindId>,
    pub checking: bool,
}
impl DashPay {
    pub async fn unfinished_transfers(&self) -> Result<UnfinishedTransfers, PlatformError>;
    pub async fn finish_transfer(&self, kind: LockKindId, txid: String, vout: u32, grant: String) -> Result<LockFinish, PlatformError>;
    pub async fn recover_transfer_quote(&self, txid: String, vout: u32) -> Result<RecoverQuote, PlatformError>;
    pub async fn recover_transfer(&self, txid: String, vout: u32, grant: String) -> Result<LockFinish, PlatformError>;
}
```

<!-- END GENERATED: dashpay-surface -->

## 4. Error codes

Stable strings; the UI picks the copy. Codes with fields carry them in the variant (`insufficient_credits{needed,
available}` and so on); a binding forwards them as parameters, as m1's review rule M-5 does.

| Error enum | Codes |
|---|---|
| `PlatformError` | `platform.unavailable`, `platform.timeout`, `platform.proof_invalid`, `platform.trust_mismatch`, `platform.context_unavailable`, `platform.signer_unavailable`, `platform.seed_mismatch`, `platform.insufficient_credits`, `platform.grant_invalid`, `platform.grant_exceeded`, `platform.broadcast_unknown`, `platform.will_be_sent`, `platform.cancelled`, `platform.restored`, `platform.needs_grant`, `platform.lease_revoked`, `platform.lease_expired`, `platform.feature_off`, `platform.sync_not_ready`, `platform.not_implemented`, `platform.price_changed`, `platform.not_for_sale`, `invalid_argument`, `network_not_open`, `wallet_not_found`, `gap_limit`, `rescan_interrupted`, `storage`, `internal` |
| `IdentityError` | `identity.not_found`, `identity.keys_missing` |
| `ProfileError` | `profile.conflict`, `profile.empty`, `profile.too_long`, `profile.unsupported_contract` |
| `RegistrationError` | `registration.in_progress`, `registration.funding_insufficient`, `registration.coins_locked`, `registration.coins_changed`, `registration.islock_timeout`, `registration.recoverable`, `registration.already_has_username`, `registration.identity_found`, `registration.identity_out_of_reach`, `registration.identity_unchecked`, `registration.unsupported`, `registration.funded_elsewhere`, `registration.funding_cancelled`, `registration.not_synced`, `registration.funding_unknown_recent`, `registration.shielded_not_ready`, `registration.quote_changed`, `registration.refunded`, `registration.payment_consumed`, `registration.registered_elsewhere` |
| `NameError` | `name.invalid`, `name.taken`, `name.contest_open`, `name.locked`, `name.unavailable_for_invite` |
| `ContactError` | `contact.ineligible`, `contact.already_contact`, `contact.request_pending`, `contact.self`, `contact.channel_broken`, `contact.payment_locked`, `contact.scan_expired`, `contact.scan_unverified`, `contact.no_username`, `contact.details_too_long` |
| `InvitationError` | `invitation.invalid`, `invitation.claimed`, `invitation.expired`, `invitation.already_has_identity` |
| `AvatarError` | `avatar.too_large`, `avatar.unsupported`, `avatar.fetch_failed`, `avatar.hash_mismatch`, `avatar.upload_unconfigured` |
| `ConnectError` | `connect.network`, `connect.unsupported`, `connect.invalid`, `connect.stale`, `connect.protocol`, `connect.no_identity`, `connect.hint`, `connect.owner`, `connect.answered`, `connect.credits`, `connect.plan_changed`, `connect.send_failed`, `connect.failed` |
| `SignError` | `sign.network`, `sign.unsupported`, `sign.invalid`, `sign.stale`, `sign.unknown_identity`, `sign.wrong_wallet`, `sign.no_eligible_key`, `sign.fee_too_high`, `sign.answered`, `sign.credits`, `sign.broadcast_failed`, `sign.outcome_unknown`, `sign.nothing_to_retry`, `sign.rejected` |
| `CreditsError` | `credits.funding_insufficient`, `credits.below_minimum`, `credits.coins_locked`, `credits.top_up_pending`, `credits.withdrawal_out_of_range`, `credits.withdrawal_landed`, `credits.earlier_withdrawal_unknown`, `credits.earlier_unknown`, `credits.move_pending`, `credits.recipient_invalid`, `credits.send_out_of_range`, `credits.fund_pending`, `credits.too_many_inputs`, `credits.quote_changed`, `credits.tip_changed`, `credits.coins_changed`, `credits.mixing_active`, `credits.move_running`, `credits.preflight_refused`, `credits.rules_unsupported` |
| `ShieldedError` | `shielded.not_active`, `shielded.not_synced`, `shielded.invalid_address`, `shielded.insufficient_funds`, `shielded.funding_insufficient`, `shielded.below_minimum`, `shielded.coins_locked`, `shielded.shield_pending`, `shielded.earlier_step`, `shielded.too_many_inputs`, `shielded.too_many_notes`, `shielded.pool_too_small`, `shielded.unrecorded_spend`, `shielded.tip_pending`, `shielded.earlier_open`, `shielded.earlier_unconfirmed`, `shielded.earlier_arrived`, `shielded.earlier_unchecked`, `shielded.paid_since`, `shielded.paid_since_unread`, `shielded.spend_pending`, `shielded.spend_refused`, `shielded.mixing_active`, `shielded.nothing_to_move`, `shielded.coins_unconfirmed`, `shielded.move_running`, `shielded.coins_changed`, `shielded.store_closed` |

- `PlatformError` carries the m1 common codes (`invalid_argument`, `network_not_open`, `wallet_not_found`, `storage`,
  `internal`), unprefixed as in m1 §4. m1's common `not_implemented` is `platform.not_implemented{call}` here, so a
  host's code table (`ServiceErrorCode`) needs both. It also carries the engine's `rescan_interrupted` (Contract-Version 49,
  0.1.x-bal §1): asset-lock funding after a rescan the user stopped part way, refused until a rescan runs again. A
  replay that runs is `platform.context_unavailable`, a wait for sync. And the engine's `gap_limit`: no receiving
  address is ready to give.
- `platform.restored` (Contract-Version 106, the R3 restore's money gate): while the network's restored mark is set,
  every lease whose flow moves funds is refused before it begins, its grants unused. The mark clears at the first full
  sync after the restore; profile, contact, DashPay-key and voting flows are not refused.
  Contract-Version 106: a mark cleared in a session without Platform leaves a Platform residue
  (`upgrade-backups/PLATFORM_PENDING`, written before the mark goes). While it is present, or does not read, every
  flow that moves Platform funds (identity, name, Platform-address, shield, shielded, evonode credit and balance-paid
  contact flows) is refused the same way, at its lease and at each call that signs without one; the evonode
  withdrawal's calls are refused (as while the mark is present, mn-engine version 32), and the asset-lock resume and
  the background withdrawal recheck wait. Core funds are not, nor is accepting a contact request and paying it from
  Core. It clears in a session with Platform once the masternode list has synced, a clean Platform-address pass and
  the shielded pass have completed and that session's drop-dead pass has run. When the gate opens in a session with
  Platform, every wallet of the network's wallet list that Platform has not checked since its load (closed, or loaded
  after the passes) keeps a row `restore_platform_pending`, written before the mark or the residue goes: while it is
  present, or does not read, that wallet's Platform funds are refused the same way, until a session with Platform has
  checked the wallet after its load and run its drop-dead pass; `restore_status` then reads `platformOnly` with
  `platformPass` while a loaded wallet has it.
- `platform.unavailable` in a session without Platform: every funds flow that needs Platform is refused with
  `PlatformError::SessionOff` before any grant is redeemed or any lease, record or signature made
  (`LeaseError::PlatformUnavailable` at its lease), regardless of the restore's state. It takes precedence over
  `platform.restored`. `SessionOff` shares the `platform.unavailable` code and carries
  `{"kind":"feature","feature":"platform"}` in the app error's data. The evonode credit
  withdrawal's calls answer `masternodes.platform_unavailable` (mn-engine), as before. Core sends, CoinJoin and Core
  transaction actions are not refused.
- During a replay (a rewind of a wallet's filter checkpoint: a rescan, an abandon's rescan, Rebuild Index, the DashPay
  backfill), the balance, the coin list and Activity can include a coin spent above the rewound checkpoint until its
  spend replays. Spends of the wallet's coins are refused until the replay is back (`rescan_in_progress`, or
  `platform.context_unavailable` for asset-lock funding). The engine stores each replay before its rewind (0.1.x row
  58), and the record's start then follows what the replay has stored: a replay a quit interrupted resumes from there
  when the session, or the wallet, opens again, before SPV scans below the stored checkpoint, and refuses spends the
  same way (from before an opened wallet is published); one the user cancelled is not resumed and stays
  `rescan_interrupted` across the restart, until a rescan from the record's start. A stored replay this build cannot
  read holds spends the same way, until a rescan from the birth height. After a fork the replay is done at the new
  chain's height, also across a restart. 0.1.x shows nothing for the transient in the UI.
- The DashPay backfill (the library scans again from a contact's request, as the contact's receiving addresses were not
  watched before) runs once per contact, not at each launch: app.sqlite keeps the contacts it covered (the wallet's
  local scope, `contacts.covered`, not in a `.dwbackup`), stored in one write with the replay of its rewind. A contact
  not listed there, with an earlier request than the one covered, or whose account the wallet does not hold, is scanned
  for; so is every contact when the record is missing or cannot be read, and at each launch while a cancelled replay
  leaves blocks out (until a rescan from its hold).
- `recovery.unsupported_output` (Contract-Version 54) is no enum's code: it is only a lock finish's
  `notApplied{error}` (§2.14) for a lock at an output other than 0, which this version cannot finish. Nothing is signed.
- `IdentityError` is reached through `PlatformError::Identity`, so every domain can return `identity.*`.
- `ProfileError` is reached through `PlatformError::Profile` (DP4-01): `profile.too_long{field, length, max}` is a
  text past the contract's `maxLength` (`field` is `display_name` or `public_message`, `length` and `max` in
  characters); `profile.empty` an edit that would leave the profile document no field (the contract requires one);
  `profile.conflict{current}` an edit whose baseline is not the profile on Platform now (`current`, as `profile`
  shows it, `None` for none); `profile.unsupported_contract` a write the DashPay contract Platform runs has profile
  fields for that this version would not carry over (update the app).
- Every other enum wraps `PlatformError` in its `Platform` variant; `code()` passes the inner code through and
  `platform()` returns it.
- **`CreditsError` also wraps `ShieldedError`** (1.0 C1a-1): a move between the Platform addresses and Shielded
  refuses with the pool's codes (`shielded.not_active`, `shielded.not_synced{account}`) unchanged. Converting a
  `ShieldedError` into a `CreditsError` moves its `Platform` variant to `CreditsError::Platform`, so each code has one
  representation. No new code.
- **`RegistrationError` also wraps `NameError` and `InvitationError`**: a registration refuses its label with `name.*`
  (including `name.unavailable_for_invite`) and its invitation funding with `invitation.*`. Converting either into a
  `RegistrationError` moves its `Platform` variant to `RegistrationError::Platform`, so each code has one
  representation.
- **`platform.broadcast_unknown`, `platform.will_be_sent` and `platform.cancelled`** are E0-04's provisional and
  cancelled outcomes (DASHPAY §2.6, "Commit points"; E0-04 owns their semantics). Every write that hands off a signed
  artifact can return them:
  `send_request`, `accept_request`, `set_private_details` (when it publishes), `enable_dashpay_keys`, `register_name`,
  `update_profile`, `top_up` and `withdraw`. For registration the state machine records the outcome in the row
  instead (`waiting`, or a `Failed` phase with `retryable`).
  - `broadcast_unknown{artifact}`: the artifact may already be out. The artifact is empty when a submission's outcome
    was not confirmed (the SDK's `StateTransitionResultUnconfirmed`, or a library `…Unconfirmed` verdict that reaches
    the generic mapping) and the write names no journal entry; the app then sends no `artifact` data and the UI, with
    nothing for `dispatch_status` to settle, never offers a retry. **The UI never offers a blind retry**: it says "may
    have been sent", and offers a retry only once `dispatch_status(artifact)` says `NotSent` (or the
    `DispatchResolved` event does, §6). A re-query of the chain or Platform is not enough: a committed entry the
    journal still holds can be resent later, so a retry on "nothing on chain" could pay twice (E0-04 review finding
    2). This mirrors m1's `send.broadcast_unknown`.
  - `will_be_sent{artifact}`: the artifact is committed and the engine will send it again, for example when the
    network is back (E0-04 Q13: "will be sent when the network is back"). **Never retried and never discarded**; the
    UI shows it as pending until `DispatchResolved` arrives.
  - **Retry, discard and what `None` means: §4.1, which is E0-04 §16.6 word for word.** The host offers a retry only
    after `DispatchResolved(NotSent)` or a `dispatch_status` of `Some(NotSent)`, and reads every `None` as unknown,
    whatever the artifact. Only the engine's funding gates apply the asset-lock reading of `None`, with the
    tracked-row check. The row-less artifacts (state transitions: `send_request`, `accept_request`, `register_name`,
    `update_profile`, `set_private_details`, `enable_dashpay_keys`, `withdraw`; and `TxDraft` sends) are §4.1's
    "state transition, `TxDraft` send" rows.
  - `cancelled`: Lock won before the hand-off; nothing was sent, and a retry is safe after an unlock.
- **Leases and grants** (E0-04's `LeaseError`, mapped as E0-04 design rev2 §16.4 has it):

  | E0-04 condition | Code |
  |---|---|
  | `lease.locked`: a lock landed while `begin_flow` redeemed the grants, or Lock won a flow's permit | `platform.cancelled` |
  | the named lease was revoked by a revoking call (lock, close, passphrase change, wallet removed, wallet closed) | `platform.lease_revoked{cause}`; for a write not yet committed this is also E0-04's `Cancelled` outcome |
  | the named lease ended (`end_flow`, the 10-minute idle reaper) | `platform.lease_expired` |
  | `LeaseError::Parked` or `NeedsGrant`: the flow needs a fresh grant (its own key passed `key_until`, an unlock, a scope or passphrase change, a budget at 0, or a lease without the call's purpose) | `platform.needs_grant{purpose}` |
  | a budget refusal: the charge does not fit | `platform.grant_exceeded{purpose, needed, remaining}` |
  | an unknown, used or other-wallet grant or lease id | `platform.grant_invalid` |
  | `LeaseError::Restored`: a funds flow while the restore's mark, or for a flow that moves Platform funds its Platform residue, is present | `platform.restored` |
  | `LeaseError::PlatformUnavailable`: a funds flow that needs Platform in a session without Platform | `platform.unavailable` |
  | the dispatch journal is unavailable, or its schema is newer (E0-04 §6.4) | `storage`, with `Notice{DispatchJournalUnavailable}` |

  `purpose` is the budget (`Funding`, `Credits`, `Spend`, `Crypto`, `Masternode`, `Voting`); `needed` and `remaining`
  are in its unit.
  **The UI's reading of `lease_revoked{cause: Lock}`** (and of `cancelled`): nothing was sent by this call; unlock and
  start the flow again. After "Accept and pay" whose accept was `Sent`, that is E0-04's C8: "Accepted — payment
  cancelled. Pay now?". **Lock stops new signatures; a write already signed when Lock lands may still broadcast until
  E0-04 P3's dispatch fence**: Lock revokes a write's lease, and its drain waits for the write's call permit (to the
  permit's deadline, E0-04 H3), but rs-sdk does not yet treat its `DispatchScope` as a hand-off fence, so a state
  transition signed before Lock (a contact request, an accept, a key upgrade) can still go out after it. Such a
  write never answers `lease_revoked{Lock}` or `cancelled`: its call returns the library's outcome, read back from
  Platform after a failure (§7 item 41).
  For a registration, `needs_grant` shows in the row as `waiting: Authorize` (vault unlocked) or `Unlock` (locked).
- **Credits.** A top-up spends Core duffs, so its shortfall is `credits.funding_insufficient{needed, available, held, held_reason}` in
  duffs, not `platform.insufficient_credits` (credits, "top up your credits"). A cap hit is `platform.grant_exceeded`;
  below `top_up_min_duffs` is `credits.below_minimum{min}`. A withdrawal larger than the balance less its fee
  reserve is `platform.insufficient_credits{needed, available}` (credits); one outside what Platform takes is
  `credits.withdrawal_out_of_range{min, max}` (credits, DP6-02). `credits.withdrawal_landed{artifact}` is a
  withdrawal that does not go through because the identity's last withdrawal, whose outcome was unknown, did (its
  document `artifact` read back; DP6-02 D24). Read before signing, nothing was sent and the grant is unredeemed; read
  after (the two shared a nonce), this one was sent at a nonce now used and its grant is spent. The host says so and
  offers no retry. `credits.earlier_withdrawal_unknown` and `credits.earlier_unknown` say that nothing was sent and
  that an earlier withdrawal, or withdrawal or transfer, can't run any more but may have: the grant is unredeemed,
  and the next call goes on.
  `credits.move_pending{id}` (data `artifact` = the move's id) is a "Move to Dash wallet" refused, unsigned and its
  grant unredeemed, because the wallet's move `id` is still `pending`, or `failed` but able to execute and this move
  would not sign its very inputs at its nonces (§2.12, §7 item 69): the host shows that move's row and offers the
  move again once it settles (no time bound: only a proved read settles it); a send (`platform_send_quote`,
  `platform_send`) is refused the same way, beside a held send that is not its exact retry, or while its exact
  retry's send is still `pending`. The host says so ("An earlier payment or move from Platform may still
  go through. Wait for it to finish, or press Retry that payment: only that same payment can go now.";
  the result sheet of a send that may still land offers that retry) and refuses before asking for the
  passphrase.
  `credits.recipient_invalid{reason}` (data `reason`: `core`, `shielded`, `network`, `own`, `malformed`) is a send's
  `to` that is no Platform address it may pay; nothing was read or redeemed. `credits.send_out_of_range{min}` (data
  `creditMinimum`: `min` credits) is a send below the output minimum, or an amount the inputs cannot carry with each
  giving at least the input minimum (`min` is the larger of the two). `credits.quote_changed` (no data) is a new
  send whose plan at signing would take its fee from another address than its quote named, or another amount from
  that address (the balances moved since the quote): nothing was signed or redeemed, and the host quotes it again for
  a fresh review ("Balances changed since you reviewed this payment; review it again").
  `credits.fund_pending{txid}` (data `txid`) is an "Add from Dash wallet" refused, nothing funded, because this
  install's fund lock `txid` is not applied yet: the host offers "Pending — finish" (`resume_platform_fund(txid)`),
  never a second lock. `credits.too_many_inputs{inputs, max}` (data `value` = `inputs`) is a fund whose lock would
  need more than `max` (50) coins: "combine coins first" (`shielded.too_many_inputs` for a shield).
  `credits.coins_changed`, `credits.mixing_active` and `credits.move_running` (no data) are a Core Max refused before
  signing, nothing tracked or sent: its inputs differ from the confirmed quote or its build differs from the
  plan (quote again), the wallet mixes (stop mixing first, or enter an amount), or another move of the wallet's
  coins runs (try again when it is done). The shielded codes of the same names are a Core Max to Shielded's
  (§7 item 92). `credits.below_minimum` and `shielded.below_minimum` of a Core Max carry `max` = `CoreMaxShort`
  (data `maxMinimum{min, duffs, leftDuffs, arrivingDuffs, arrivingClears, arrivingBlock, heldDuffs, heldReason,
  otherArrivingDuffs}`).
  With positive `duffs`, Max says it can move only that amount, less than `min`, and says other accounts' coins
  stay when `left_duffs` > 0. With zero `duffs`, it explains whether the arriving coins clear the floor after
  confirmation, stay held, exceed the input cap, remain below the floor, or are in another account. With nothing
  arriving it says it has nothing to move (`left_duffs` > 0), else that the wallet has nothing to move
  (§7 items 108 and 110).
  Core Max's `credits.coins_locked` and `shielded.coins_locked` carry `data.reason` for a mixed `denomination` and an
  `unavailable` coin, and `userLocked` or `reserved` for one of a mixed leg; a coin the funding policy refuses carries
  none. The funding
  codes `registration.coins_locked`, `credits.coins_locked` and `shielded.coins_locked` follow the funding
  policy under registration costs. A shortfall reports the held amount and its primary reason when known,
  without the coins that dust protection keeps out.
  `credits.top_up_pending{txid}` is an earlier top-up of the identity not
  applied yet: the host offers `resume_top_up(txid)`, never a second funding; when its `PendingTopUp` is
  `consumption_unknown`, or a resume answered `ConsumptionUnknown`, also "My credits arrived" (`resolve_top_up(txid)`).
- **Contacts.** `contact.ineligible{reason}` carries the `Eligibility` that refused (never `Ok`), so `NoDashPayKeys`
  leads to "Enable DashPay keys". `contact.scan_expired` is an expired `dapk` proof or a stale or used scan id: "this
  QR code has expired; ask for a new one". `contact.scan_unverified` is a scanned user link or code whose username
  Platform does not give to it (iOS: "… couldn't be verified on the Dash network. The QR code may be outdated.").
  `contact.no_username` is `my_user_link` for an identity with no name. `contact.details_too_long{bytes, max}` is
  `set_private_details` with an alias and note whose DIP-15 encoding exceeds `max` (2031) bytes.
- Refusals §3.6 names no code for, so that every DP task uses the same one:
  - a write from a watch-only wallet, or with a locked vault and no lease: `platform.signer_unavailable`;
  - a Platform write before SPV's masternode state has synced ("Waiting for the network to sync", §3.7), and money
    that would move on data verified only through the fallback (§2.2 rule 5): `platform.context_unavailable`
    (DP3-04's gate, item 55; a re-fetch it makes that SPV and the trusted service disagree on is
    `platform.trust_mismatch`);
  - `discard_registration` unless its funding reads `NotSent` or `None` (§4.1; the journal decides, not the
    phase), an unknown draft, candidate or faucet key id, an
    `initial_profile` avatar candidate without a URL: `invalid_argument`;
  - a call for a feature the build or the settings leave off (the faucet, Imgur): `platform.feature_off{feature}`;
  - an outcome that is unknown after a hand-off, a committed artifact the engine will resend, or a flow cancelled by
    Lock before one: `platform.broadcast_unknown`, `platform.will_be_sent`, `platform.cancelled` (above).
- Parameters: `grant_exceeded{purpose, needed, remaining}`, `needs_grant{purpose}`, `lease_revoked{cause}`,
  `broadcast_unknown{artifact}`, `will_be_sent{artifact}`, `insufficient_credits{needed, available}` (credits),
  `funding_insufficient{needed, available, held, held_reason}` (duffs, both domains), `below_minimum{min, max}` (duffs; `max` a Core Max's),
  `feature_off{feature}`, `not_implemented{call}`, `keys_missing{purpose}`, `recoverable{draft}`, `invalid{rules}`,
  `ineligible{reason}`, `payment_locked{txid}`, `details_too_long{bytes, max}`, `too_long{field, length, max}`.

### 4.1 Funds committed and dispatch status (E0-04 §16.5 and §16.6, word for word)

Copied word for word from the E0-04 design (`docs/design/E0-04-grants-leases.md` at `723d9d3`, amendment 2). The
section and rule references inside (§2a.5, §5.5, §6.2, §6.5, H11, H16, I1, N-3, the J step) are E0-04's. Where
anything else in this contract reads differently, this subsection wins.

#### E0-04 §16.5 Two flags

- **`holds_key`** = `LeaseView.own_key && state ∈ {Active, AwaitingProof}`.
- **`funds_committed`**: true once a funding of the flow has committed and is not definitely unsent. It is the only
  definition, used by `LeaseView`, `RegistrationStatus` and the copy, and E0-08 copies it (N-3):
  - **Mode A:** an asset lock of the flow has its journal entry in `Committing`, `Dispatching`, `Ambiguous` or
    `PreFence`, or has a tracked row with no entry (unknown provenance, §6.5).
  - **Mode B:** a funding marker of the flow exists, or a tracked row matches the draft's own funding key, and the
    funding's status (§2a.5) is not `NotSent`. The marker is taken in the J step that takes the funding call's
    permit, and is durable before the call starts, so the flag turns on with the permit and survives a restart.
  - **Not committed:** no entry and no row (never registered); an `Unsent` entry, whether its lease is live (not
    committed yet) or its origin is dead (never can be); a `Revoked` entry. So a lock that Lock revoked and one
    still being built both read false, and "Lock to cancel" shows exactly while Lock still cancels.

  A contact request's or profile's `MaybeSent` transition does not set it: those are not funding.

#### E0-04 §16.6 `dispatch_status`, retry and discard

- `DashPay::dispatch_status(artifact: String) -> Result<Option<DispatchState>, PlatformError>`, async. `artifact`
  is what `broadcast_unknown{artifact}` and `will_be_sent{artifact}` carry: a txid, a state-transition hash, or a
  funding step id (`registration/<draft>/funding`, `topup/<id>/funding`). Mode B uses the step id whenever the
  engine never saw the funding's txid (§2a.5).
- `DispatchState`: `WillBeSent`, `MaybeSent`, `Sent`, `NotSent`. `None` means the engine has no entry.
- **What it answers**, first matching row wins:

  | Artifact | Evidence | Answer |
  |---|---|---|
  | any | an attempt or a Resend finished `Sent`, or the wallet has seen the transaction (its row is `InstantSendLocked`, `ChainLocked`, `Consumed` or `RecoveredFromChain`) | `Sent` |
  | asset lock, Mode A | entry `Dispatching`, `PreFence` or `Ambiguous` (the catch-up restores a lost row, §6.5) | `WillBeSent` |
  | asset lock, Mode A | entry `Unsent` with a live origin, or `Committing` | `MaybeSent` |
  | asset lock, Mode A | entry `Revoked`, or `Unsent` with a dead origin; Repair's self-spend ChainLocked | `NotSent` |
  | asset lock, Mode A | no entry, but a tracked row of any status | `MaybeSent` (unknown provenance, §6.5) |
  | funding, Mode B | §2a.5's table | as there |
  | state transition, `TxDraft` send | an attempt running or `possibly_out`; a resumable step's marker | `MaybeSent` |
  | state transition, `TxDraft` send | its tombstone (§5.5); a different transition this engine signed is proved executed in its nonce slot (H16) | `NotSent` |
  | any | none of the above | `None` |

- **What `None` means depends on the artifact's kind:**
  - **an asset lock** (a funding txid or step id): never registered. Its entry (in Mode B, its marker) precedes
    tracking and every transport (I1), and an entry outlives its row (§6.2). So with no entry and no row, nothing
    was or can be sent;
  - **a state transition or a `TxDraft` send:** unknown, read exactly as `MaybeSent`. Row-less entries and their
    tombstones live in one process (§5.5), so after a restart `None` is all the engine can say.
- **Who applies the asset-lock reading.** The artifact string does not carry its kind (a txid and a transition hash
  look alike), so:
  - **the host reads every `None` as unknown**, and only `Some(NotSent)` allows a retry it offers (H11). It loses
    nothing by this. It holds only artifacts from `broadcast_unknown` or `will_be_sent`, which the engine reports
    after their record exists, so an asset lock the host holds reads `None` only once its record was erased (a
    wiping removal, or a journal deleted by hand);
  - **the engine's funding gates apply the asset-lock reading.** They ask about a flow's funding step, whose kind
    they know: `discard_registration`, and DP1-02's "Register again", which discards first. With no entry, no
    marker and no tracked row matching the step (in Mode A by its txid, in Mode B by the draft's own funding key or
    the marker's), the step never built a lock, so the gate allows it.
- The `broadcast_unknown` retry rule is "after `DispatchResolved(NotSent)` or a `NotSent` status", never "after a
  re-query shows nothing was sent".
- `discard_registration` is allowed only when the registration's funding reads `NotSent` or `None`; otherwise
  `invalid_argument`. That implies `!funds_committed`, and it also refuses a live `Unsent`, whose flow is still
  building.
- `resume_registration` acts on any state.
- `finish_asset_locks` is not gated by the journal: it resumes committed locks.

## 5. Records

The shapes are in §3. What they mean, where the name does not say:

- **`PaymentLock`, `ActivityItem`** (§2.5, item 90). `source` is `core`, `shielded` or `platform`; `reference` is a
  Core txid or a payout's reference (a Platform move's id, or one the engine makes for a shielded spend), and `txid`
  equals it: a host reads `source` before treating `txid` as a Core txid. `ActivityItem.core_txid` is the Core
  transaction once the wallet has seen it (a payout's asset unlock, matched by address and amount; a Core payment's
  own txid). A payout shows from its row at once, `amount` its `expected_duffs`; one never sent is left out.

- **`UnfinishedLock`, `LockFinish`** (§2.14). `origin` says who signed the lock's funding (`thisDevice`) or that a
  restore read it back (`restored`); nothing in a lock says whether Platform already took it, so `checking` is not a
  failure: "This transfer may already be finished. Choose Check again to confirm it. If its amount wasn't added yet, Check again tries to add it. If it still shows Checking, try again later." `unsupported`: "Can't be finished in
  this version"; `tooSmall`: "Too small to finish: worth less than the Platform fee" (neither is offered a Finish).
- **`DashPayStatus.NoIdentity{reason}`.** `None` means the user can join. `WatchOnly`: the wallet has no keys
  ("This wallet can't use DashPay because it has no keys"). `WaitingForSync`: Core or masternode sync has not finished,
  so Join is disabled (F1, DASHPAY §2.2 rule 5).
- **`StartupStatus`.** The library's seven `WalletStartupStatus` values plus our own `NotRun`, `Starting`,
  `WaitingForNetwork` and `IdentityUnsettled`. `WaitingForNetwork`: the bring-up ended unanswered before SPV had the
  masternode list, which strict trust checks Platform's proofs against, and runs again once it is in; never with the
  trusted service's quorum keys. `IdentityUnsettled`: the bring-up ran with a locked vault and no signers ("identity unsettled", §3.2) and runs again
  at the first unlock.
- **`unverified`** on `IdentitySummary`, `ContactSummary`, `UserHit` and `ScannedContact` (DEC-125, positive
  provenance): once the trusted-quorum fallback has served a read in this installation (a persisted latch, the
  global setting `trust.fallback_used_at`), Platform data counts as unverified unless dw-appdb's `dp_trust_verified`
  has a record for it. The latch is durable before use (DEC-135, DEC-139, DEC-143): the fallback serves a fetch only
  after the latch is committed and a full WAL checkpoint has made it power-loss durable (app.sqlite runs
  `synchronous=NORMAL`, under which a commit alone is not synced); if either fails, that fetch fails or degrades as
  if there were no fallback. Durability is established, never inferred: each process checkpoints before its first
  fallback use, even when the latch is already on file, since a row left by a refused checkpoint is readable but
  unsynced. A latch read back at open, or one that cannot be read, still counts as set for classification. Records are written by E0-10b when a fetch verifies against SPV-held quorum keys (kinds
  `identity` for an identity and its keys, `profile`, `contact_request` keyed `sender:recipient:$createdAt`,
  `dpns_label` keyed by the homograph-normalized label with a digest binding the spelling shown and the owner,
  `payment` keyed by txid; a contact's identity has no record of its own, its verified `contact_request` binds the
  keys and the xpub the channel uses); the table is global and not
  exported, so a restored wallet's data verifies again. A record is bound to content (DEC-183): it stores a digest of
  the entity's canonical bytes as verified, naming its encoding version (`v2:` and a SHA-256), and data counts as
  verified only while the digest of what the library holds now equals it. An entity the library replaced after it
  verified (from any source, the fallback included) reads as unverified until a fetch of the new content verifies;
  records written before the digest existed verify nothing. A record says that this content verified, not that it is
  current. An identity's balance is not covered. Absence fails closed: data the library keeps in memory after
  a refused store, or that reached the store by any path, is unverified until a record exists. An `IdentitySummary`
  is unverified if its identity, its shown profile or any name in its `names` is (a hidden contested or pending name
  does not count); a `ContactSummary` as §2.4 `contacts` lists. In contact summaries an outgoing request from the
  wallet's identity to the contact can use an exact legacy `contact_request` record when it has no
  `contact_request_sent` record. Incoming requests use only their own `contact_request` record. Before the latch is set
  nothing is unverified. Builds before E0-10b served the trusted service's
  keys without setting it, so an installation that already holds wallets starts latched (dw-appdb migration
  `trust_digest`): its data reads as unverified until re-fetched. "As of" times for offline data come from `sync_status().last_pass`. `Counterparty` and the inviter in
  `InvitationStatus::Valid` carry no flag: they are display data, and DP3-04's money-move gate (item 55) checks
  `dp_trust_verified` (with the latch) itself before any payment, whatever the record says.
- **`QuorumSource`.** `Spv`; `TrustedFallback` (before masternode sync, reads only, results unverified); `Trusted`
  (the developer toggle, or the degraded mode of §2.2). E0-10a failed, so 1.0 reports `Trusted` (DEC-168) until H-09
  turns on full enforcement. E0-10b's provider (`docs/design/E0-10b-trust-provider.md`) refuses a quorum key SPV and
  the trusted service disagree on with `platform.trust_mismatch`; any other quorum key it cannot supply (an unknown
  quorum after masternode sync, a fallback latch that cannot be made durable, the trusted service unreachable while
  SPV does not verify the quorum) fails the proof as `platform.context_unavailable`, not `proof_invalid`: the proof
  was not judged.
- **`RegistrationStatus`** mirrors a `dp_registration` row. `phase` is the §3.4 state.
  `temporary_name_outcome` is `registered` when the temporary username was registered, an error
  code when its attempt failed, and absent before an attempt or on a legacy row.
  A successful `register_name` for that identity and temporary label records success.
  - `waiting` says what a parked or slow flow waits for, and so which line the UI shows: `Unlock` ("Unlock to finish";
    the flow parked keyless, and `resume_registration` needs a grant), `Authorize` ("Confirm to finish": the vault is
    unlocked but the flow's grant died with an unlock, a scope or passphrase change, or its budget ran short; the
    resume needs a grant), `Sync` ("Waiting for the
    network to sync": a restored row held until SPV sync, §3.4 Restore rule 1, or a write held by §2.2 rule 5),
    `InstantSend` and `ChainLock` (the proof wait; E0-04 `Parked{ProofWaiting}` is `ChainLock`), `Network` (DAPI or
    the peers unreachable; retried on reconnect), `Startup` ("Waiting for DashPay to start": SPV has synced but the
    wallet's DashPay bring-up has not answered which identity indexes the seed uses; the engine runs it again, §7
    item 46), `NeedsFinish` ("An earlier registration's payment showed up. Run
    Tools ▸ Repair ▸ Finish transfers to recover it, and this registration continues": "The wedge" below). `None` while the flow runs, and after it ends. A grant is needed
    exactly for `Unlock` and `Authorize`: when a ChainLock-parked flow's proof arrives and it needs keys again, the
    row moves to `Unlock` (vault locked or mixing-only) or `Authorize` (unlocked), so the host never prompts during
    the wait and never has to guess. A rebind with "require authentication for every payment" on also moves the row
    to `Authorize` or `Unlock` (E0-04 DEC-67). There is no separate `needs_grant` field.
  - `running`: a driver runs the flow (item 53); `waiting` is then that run's wait, else what a resume waits for
    first.
  - `holds_key`: `LeaseView.own_key && state ∈ {Active, AwaitingProof}` (E0-04 §16.5). The copy is E0-04
    §16.10's, chosen in its order: C2 ("Lock stops new signatures; a transaction already signed may still be sent")
    while a library call of the flow runs; otherwise C3 ("Funds committed — finishing. Lock to stop; you'll finish
    after you unlock") when `funds_committed` and a further signature is needed; otherwise C1 ("Registration in
    progress — Lock to cancel").
  - `funds_committed`: E0-04 §16.5's definition, copied word for word in §4.1 and the only one, shared with
    `LeaseView.funds_committed` and the copy: true once a funding of the flow has committed and is not definitely
    unsent. Mode A means the journal states and the entry-less tracked row listed there, and Mode B (without the
    platform PR) a funding marker or a tracked row matching the draft's own funding key. A live `Unsent` entry and a
    `Revoked` one are not committed, so "Lock to cancel" shows exactly while Lock still cancels. While it is true,
    discard is refused ("Funds committed — finishing", F2).
  - `contest_ends_at` while `Contested`; `failure` when `Failed`: the phase it stopped in, the code, `retryable`, and
    `needed`/`available` for the `*funding_insufficient*` and `insufficient_credits` codes.
  - `name_failure` and `profile_failure`: the code a name or initial-profile step ended with after the identity was
    registered (§2.2 "Settled after the identity"), on a `Done` row. The UI offers `register_name` for the identity,
    or the profile edit.
- **`RegistrationFunding`.** `CoreBalance`, `Invitation{link_id, request_inviter}` (a `stash_invitation` id; DP5-02,
  below; `request_inviter` false sends the inviter no contact request, item 64),
  `ExistingIdentity{identity}` (the id goes to the row's `identity` column), `Shielded{denomination}` (the quote's
  `readiness.denomination` in credits, item 94), `PlatformAddresses{funding_credits, fee_reserve_credits}` (the
  quote's `platform` numbers, item 97), and `FaucetAssetLock{key, proof}` for developer builds:
  - The faucet's `POST /api/asset-lock-proof` takes only a compressed public key and returns the `assetLockProof`
    (hex), the txid and the credits. So the engine keeps the key: `prepare_faucet_lock` derives a fresh registration
    asset-lock key (`m/9'/c'/5'/1'/…`, the `PlatformFunding` scope) and returns its id and public key; the host posts
    the public key to the faucet; `FaucetAssetLock{key, proof}` carries the id and the proof. No private key crosses
    the facade, so the variant needs no `BearerSecret`, and the legacy `/api/faucet` route that returns keys is not
    used.
  - The lock is not one this wallet built or tracks, so DP1-02 funds it through the **invitation-claim path** (the
    proof plus a key the engine holds, as `claim_invitation` does), not through
    `AssetLockFunding::FromExistingAssetLock`, which needs a tracked lock and re-derives its own credit-key path.
  - The outpoint comes from the proof. DP1-02 writes it to `asset_lock_outpoint` in the one canonical text of the §3.6
    note (lower-case hex txid, `:`, decimal vout) and refuses a proof it cannot parse with `invalid_argument`.
- **`InitialProfile`** is the profile entered at Draft, kept in `dp_registration.initial_profile` until
  `ProfileCreated`, across restarts and restores. `avatar_candidate` must name a candidate whose `url` is set: one
  prepared from `Url` or `Gravatar`, or a `File` candidate after `upload_avatar`. The engine stores that URL with the
  candidate's hash and fingerprint, never the candidate id, and **registration never uploads**: no third-party call in
  the funding flow, no image published before funds are committed, and a quote that does not upload. A candidate
  without a URL is `invalid_argument`.
- **`RegistrationQuote`.** `total_duffs = lock_duffs + fee_duffs`; `grant` is the `PlatformOp{max_duffs, max_credits}`
  to ask for: `max_duffs` covers the lock and fee, `max_credits` the identity creation, the name and the profile.
  An invitation's quote has `lock_duffs` the invitation's funding, `fee_duffs`, `total_duffs`, `available_duffs`
  and `max_duffs` 0, and `max_credits` with the request to the inviter (item 63). `readiness` is set for `Shielded`
  funding only (`ShieldedReadiness`, item 94); that quote has every duff field 0. `platform` is set for
  `PlatformAddresses` funding only (`PlatformRegistrationQuote`, item 97); that quote has every duff field 0 too.
- **`TopUpFromPlatformQuote`** (1.0 C3a). `debit_credits = credits + ` the top-up's fee bound for the plan's inputs
  (#2276), `grant.max_credits = debit_credits`, `grant.max_duffs = 0`. `inputs[0]` is input 0, the fee source; what it
  keeps is at least the reserve (the larger of three times `fee_credits` and that bound). The claims sum to `credits`.
  Hosts show `debit_credits` as "Total, up to".
- **`PlatformShieldQuote`** (1.0 C1a-1). `debit_credits = credits + pool_fee_credits + fee_reserve_credits`, and
  `grant.max_credits = debit_credits`, `grant.max_duffs = 0`. `inputs[0]` is input 0, the address the fee comes from,
  its claim with `pool_fee_credits`; its proved balance less that claim is at least `fee_reserve_credits -
  pool_fee_credits`.
- **`GrantRequest`** (in every quote, and from `grant_request`): the caps of the `PlatformOp` grant an action needs,
  computed with the engine's own fee bound (E0-04 §4.2), so a host never sizes `max_credits` from `cost_table()`. The
  engine charges no more than it quoted; a quote that went stale (a fee change) is `platform.grant_exceeded`, and the
  host quotes again.
- **`FlowKind`** names what a lease is for; `AcceptAndPay` carries both the `PlatformOp` grant and the payment's
  `Payment` grant. `Voting`, `MasternodeRegistration` and `KeyChange` are the masternode flows (item 59), with `SharedMasternode` (item 65) and `Dissolution` (item 66), and `MasternodeWithdraw` an evonode's Platform credit withdrawal (item 86); `Withdraw` also pays a transfer of an identity's credits to the wallet's own Platform address (item 93); `Proposal` pays a governance proposal's fee (item 60). **`DispatchState`** and **`DispatchResolved`** are the journal's view of a handed-off artifact (§2.11,
  §6). **`LeaseView`**, `LeaseStateView` (`Active`, `AwaitingProof`, `Parked{reason}`, `NeedsGrant`,
  `Revoked{cause}`, `Ended`) and `BudgetView{purpose, ceiling, spent}` are E0-04 §4.6's view, owned here
  (E0-04 §16.1); `AwaitingProof`'s deadline is `key_expires_in_secs`. **`RevokeCause`**: `Lock`, `Close`,
  `PassphraseChange`, `WalletRemoved`, `WalletClosed`. **`DispatchResolved.wallet_id`** and **`LeaseView.wallet_id`**
  are lower-case hex, as `WalletId` displays.
- **`UsernameCheck.rules`** is the whole checklist with a pass mark per rule. `NameAvailability::Invalid{rules}` and
  `NameError::Invalid{rules}` list only the broken ones.
- **`Relation`** is relative to one of the wallet's identities: the `identity` argument, or the main identity for
  `search_users`, `resolve_user` and `verify_scanned`.
- **`ChannelState`.** `NotEstablished`; `SetupPending` (contact crypto waits for an unlock); `Ready`; `Broken`
  (`payment_channel_broken`).
- **`RequestOutcome`.** `Pending{request}` after a send; `Established{request}` when both directions exist (an accept,
  or a send to someone whose request was already in). `request` is our request's `$createdAt` in ms, the id the
  journal uses for requests (`EventKind` below): the library's `ContactRequest` carries no document id.
- **`ScannedContact.code`** (`ScannedCode`, tagged `kind`): `user_link`, or `auto_accept_claim{scan, expires_at}`
  when the payload carried a `dapk` key, unconfirmed until the recipient accepts (§2.4 `verify_scanned`); pass `scan`
  to `send_request`. `unverified` is the shown name's or profile's provenance, as on `UserHit` (either one
  unverified sets it); it says nothing about the QR key's claim.
- **`IdentityKeyInfo.contract_bound`** and **`contract_bound_document_type`**: keys 4–5 are bound to the DashPay
  contract's `contactRequest`.
- **`EventKind`** covers the §3.5 journal: `UsernameRegistered`, `ContestWon`, `ContestLost`, `ContestLocked`,
  `RequestReceived`, `RequestAccepted`, `ContactEstablished`, `PaymentReceived`. **`DashPayEvent.reference` per kind:**
  the label for the name kinds (`UsernameRegistered`, `Contest*`: "You won @alice"), the contact-request id for the
  request kinds, the txid for `PaymentReceived`. `contact` is empty for the name kinds. The journal's `ref` column holds
  the same value, with two refinements the changeset tap (E0-06) writes and the reader (DP2-05) follows:
  - **name kinds** store `<label>@<stamp>`, so a name that leaves and comes back is a new event (dw-appdb's `dp_events`
    rule; DPNS labels have no `@`, and the reader drops `@…` for `reference`). The stamp is the name's `acquired_at`
    (ms) for `UsernameRegistered`, omitted with the `@` when the library has none, and the contest's `ends_at` for the
    `Contest*` kinds, with the watch row's label as written (DP1-04 writes every outcome the same way, item 45);
  - **request kinds** use the request's `$createdAt` in ms as its id: the library's `ContactRequest` carries no
    document id, and with `contact` it names the request. `RequestReceived` cites the incoming request;
    `RequestAccepted` (ours came first) and `ContactEstablished` (we accepted theirs) cite the contact's request.
  - **contact events are once per relationship:** a rotated request (a key rotation re-sends it with a newer
    `$createdAt`) is no news. `RequestReceived` is skipped once the contact has any contact row; `RequestAccepted`
    and `ContactEstablished` once it has either of them.
  - **catch-up (DEC-114, DEC-125 monotone boundary, DEC-135, DEC-139, DEC-143):** each wallet has a catch-up
    boundary, the local, unexported setting `dashpay.catch_up_before` (UNIX seconds). Every recovery phase start
    moves it to `max(boundary, now)` in one atomic upsert whose returned value the cache takes (also only ever
    raised), so overlapping starts cannot lower it. The phase starts are `discover_identities`, a names pass, and a
    bring-up that starts a recovery, at its Platform pass's admission (after key acquisition): a restore's (no
    identity on file, not created here), or that of a wallet with identities a discovery stored that no bring-up has
    replayed yet, whichever path admitted it (the bring-up the discovery queues, or the one that replaces it when SPV
    was stopped). That discovery marker is consumed only after the advance it guards has completed, so an attempt
    stopped before its pass (or during the advance), or an advance that could not be stored, leaves it for the next. The marker is in memory: a session
    closed, or the wallet unloaded, before that bring-up drops it, like the names pass it owes. A plain warm start is no recovery
    and never moves the boundary, so what arrived while the app was closed is news and notifies. The first
    bring-up in this installation sets the boundary if absent. Apart from the discovery marker, nothing is carried
    between phases, and nothing moves the boundary back. An event is stored read (no OS notification, DASHPAY §2.7) when its **authoritative** time predates the
    boundary: a request's `$createdAt`, a relationship's later request, a payment's confirmed block time and a name's
    marketplace row time (transfer, else creation), the last two read from the persister. Local fetch or
    observation time (a name's `acquired_at`, the history's first-seen) is never an age. Everything else, an
    unconfirmed payment or an event with no authoritative time, is news, inside a phase or not, except a name with
    no authoritative time once the wallet has a boundary (every wallet after its first bring-up here): it is
    stored read, whether a restore's names pass listed it (each pass raises the boundary to its start) or the
    wallet registered it (its flow and the profile announce it) (wave 6, 2026-12-12; closes DEC-114 (4)'s residual).
    Disclosed: a name another install of the same seed registers is undated here too and is stored read with no
    announcement; cosmetic, as the bell never notifies a name.
    A row's `at` is the event's authoritative time where it has one (seconds), else the write's own time.
  - **declared residual (DEC-114, unchanged by DEC-125):** an old event other than a name with no authoritative
    time may show as unread once. It is cosmetic: no trust decision or money movement depends on read state, and
    no reconciliation is built for it.
  - **trust is not the tap's (DEC-125):** provenance is positive (see `unverified` above), so nothing the tap writes
    or fails to write can make data count as verified, and `store` is never refused for trust. Journal rows and
    signals follow the persister's acceptance and stay best-effort display data. The `dp_trust_unverified` table
    of the `dashpay` migration is dormant: nothing writes it, and it stays only because the schema is append-only
    and the `.dwbackup` wallet rows (E0-07) list it.
  - **contest watches:** a label in `dp_contest_watch` that becomes an owned name journals only its
    `UsernameRegistered`, stored read; its `ContestWon` (ref the row's label and `ends_at`) is DP1-04's watch's to
    journal, aged by the block that resolved the poll (item 45). The watch deletes the row once the contest
    resolved and, for a win, the library lists the name; a row left behind would hide a later purchase of the label.
  - **the feed (DP2-05):** `DashPayEvent` is a journal row as stored, with `reference` as above (`@…` dropped, `None`
    when empty) and `contact` `None` when empty; `at` is when the row was journaled (UNIX s, local), `read_at` when it
    was read (stored read: the journal time). A row of a kind this build does not know is left out. Read state is
    `dp_events.read_at`, so it travels in `.dwbackup` with the rows (dwbackup-v1 §3.1); the catch-up boundary does
    not, so a restore from a bundle keeps the bundle's read state and journals later history read.
  - **news (DP2-05):** a row the tap's write **inserted** unread, of a kind that notifies, is news:
    `EngineEvent::DashPayNews` (§6). The kinds that notify are `RequestReceived`, `RequestAccepted` and the
    `Contest*` kinds. `ContactEstablished` is our own accept and `UsernameRegistered` our own name (iOS
    notifies contacts only), and `PaymentReceived` is announced by the transaction's `NewTransactions` (DASHPAY F16: OS
    notifications through the existing notifier). The
    dedup key is the journal's: `(wallet_id, identity, kind, contact, ref)`, with the once-per-relationship rule
    above, so a replayed changeset, a restart, a re-sync, the same request reached by a sync pass and by an accept's
    read-back, and a key rotation add no row and no news; rows a `.dwbackup` import or catch-up writes (stored read)
    are never news. DP1-04's contest outcomes are journaled through the same writer (`ChangesetTap::journal`) and
    become news with no change here. While the vault is locked news is sent all the same: it carries public data only (ids, a kind, a label, a
    request time, a txid), never an alias, a note or an amount, and a host's notification text names the contact by
    username or display name, never by alias. A removed wallet's undelivered news is dropped, and its rows go with its
    tombstone (DEC-210), whose trigger also drops a write still in flight, so it makes no news; a write that began
    before the removal and lands after it makes no news and leaves no count either (the tap's per-wallet epoch,
    which a restore's rollback moves too).
- **`ProfileEdit`** is the whole new profile. `AvatarChange`: `Keep`, `Remove`, or `Set{candidate}` with a
  `prepare_avatar` candidate (after `upload_avatar` when `needs_upload`). Texts are trimmed and an empty one is
  `None` (DP4-01). `baseline` is what the edit was made against: `Some(ProfileBaseline{profile})` with the profile
  `profile` showed (`None` for none), or `None` to replace whatever Platform holds; serde's default is `None`.
  **`ProfileField`** (`display_name`, `public_message`) names the text a `profile.too_long` refers to.
- **`AvatarSize`.** `Small` is 128 px, `Large` 256 px. `AvatarImage.png` is the engine-re-encoded thumbnail, never
  the original bytes, as base64 in JSON.
- **`CostTable`** (DP1-06). The protocol version priced; credits per action (`contact_request`, `profile_update`,
  `contact_info`: an upper bound, the document at its largest priced with every tree it writes at 2^48 entries and
  Drive's estimated processing doubled, §7 item 44; `enable_dashpay_keys`: the
  IdentityUpdate fee plus the two keys' storage); `credits_per_duff` (1000); `top_up_fee`, what Drive requires a
  top-up's lock to hold before it processes it (`calculate_min_required_fee`), which the quote subtracts: not the fee
  charged, which Platform meters and which was far below it on testnet, so the quote's credits err low as far as
  measured (§7 item 46); `top_up_min_duffs` (0.01 DASH, or `top_up_fee` in duffs if larger);
  `platform_top_up_reserve`, what one Platform address holds besides the amount to pay a top-up of it alone (input 0's
  reserve for one input, §2.8 `top_up_from_platform_quote`), which a top-up from Shielded moves along; and the thresholds,
  Android's: `empty_credits` is the dearer of a contact request and a profile update, `low_credits` ten of them.
  **`CreditLevel`**: `Empty` below `empty_credits`, `Low` at or below `low_credits`, else `Ok`.
  **`TopUpQuote`**: `total_duffs = duffs + fee_duffs` is what the grant must cover.
  **`TopUpOutcome`**: the lock's `txid` and its `TopUpState` (§2.8); `AlreadyApplied` means the library holds the
  lock applied before this call, so the call added nothing; `ConsumptionUnknown` means Platform answered "already
  consumed" without proof, so the call added nothing and the lock stays pending. **`PendingTopUp`**: a lock
  `pending_top_ups` lists; `proved` means `resume_top_up` applies it at once; `consumption_unknown` means a lock a
  top-up of this wallet funded is final and Platform's consumption of it unknown (`resolve_top_up`).
  **`StuckTopUpFunding`**: a step `stuck_top_up_fundings` lists; `identity_index` is `u32::MAX` for a step name it
  cannot parse and `identity` is `None` when the wallet holds no identity at that index; `worked_on` is its lock's
  txid while the top-up that signed it runs. **`WithdrawQuote`**:
  the credits taken, the fee reserve in credits and the duffs expected (§2.8). **`WithdrawOutcome`**: `withdrawal` is
  the withdrawal document's id, as `withdrawals` lists it. **`Withdrawal`**: one withdrawal document; `to` is `None`
  when its script is no address of the network, `expected_duffs` when Platform's conversion refuses it.
  **`WithdrawToPlatformQuote`** and **`WithdrawToPlatformOutcome`**: the transfer to an own Platform address (§2.8,
  item 93); `to` is bech32m, `transition` the hex SHA-256 of the transition.
  **`WithdrawalStatus`**: the document's `status` (`Queued`, `Pooled`, `Broadcasted`, `Complete`, `Expired`,
  `Failed`), `Unknown` for one this version does not know; `Failed` is terminal and Platform keeps the credits.
- **`Counterparty`** is the record history and transaction records gain as `counterparty` (DP3-02, item 47); here
  it is also the inviter in `InvitationStatus::Valid`. In a history record its `username` comes from the contacts'
  username cache (filled in the background; a landing name sends `Platform{Contacts}`) and its `display_name` and
  `avatar_url` from the cached profile.

## 6. Outside the facade

Parts of DASHPAY §3.6 that change existing engine types. They land with the tasks named, not in E0-08, because each
changes code paths or bindings that would otherwise need behaviour now:

| Item | Task |
|---|---|
| `TxDraft` gains `Recipient::Contact{identity, contact, amount, subtract_fee, note}`. **Done (DP3-01):** as `TxDraft::set_contact_recipient(ContactRecipient{…})`, the same fields, making the contact the draft's only recipient (item 48; m1 §2.7) | DP3-01 |
| History and transaction records gain `counterparty: Option<Counterparty>`. **Done (DP3-02, item 47):** on m1's `TxRecord` (so `history_page` and `tx_detail`'s records); `dw-app`'s `TxRow` binds it (optional), `dw-ffi` withholds it until E0-13 | DP3-02 |
| `NoticeCode` gains `PlatformTrustMismatch` (E0-10b) and `DashPayStartupIncomplete` (E0-05). `dw-ffi` maps `NoticeCode` one to one, and the Swift bindings are frozen until E0-13. **Done (E0-05, E0-10b):** both are engine-side, and `dw-ffi` withholds them until E0-13 binds them. `PlatformTrustMismatch` goes out once per quorum and session; its detail names the LLMQ type and quorum hash | E0-05, E0-10b, E0-13 |
| `NetworkSession` gains `quorum_source()` (sync) and the developer toggle `trusted_quorums_only()` / `set_trusted_quorums_only(on)` (the global setting `trust.trusted_only`): quorum keys from the trusted service only, SPV not consulted. **Done (E0-10b).** Not a user setting; the binding exposes it in developer builds | E0-10b, E0-13 |
| `EngineEvent::Platform{network, wallet_id, change: PlatformChange}` (§3.5). **Done (E0-06):** `PlatformChange` is `Identities` (identities, their keys and profiles), `Contacts{identity}`, `Registration{draft}` (`draft` is the `dp_registration` id as decimal text; `None` for a lock no row names, a top-up), `Payments{identity}`, `Names`, and (DP2-05) `Events{identity}`: the identity's feed or unread count changed (rows journaled, read or recounted). The tap sends no `Startup` change; the bring-up does (BL-153, version 23): `Startup` when a wallet's `dashpay_startup` outcome or named identity changes. Release 0.1 (version 40) adds `PlatformAddresses`: a Platform-address sync pass changed the wallet's balances, or a move to Core was recorded or settled (§2.12). `dw-ffi` withholds the variant until E0-13 binds it | E0-06, E0-13 |
| `EngineEvent::DispatchResolved{network, resolved: DispatchResolved}`, sent when a provisional outcome settles. Its sources are E0-04 §4.6's: a Resend is accepted, or the wallet sees the transaction (`Sent`); a reload refuses and cleans up an `Unsent` row (`NotSent`); a row-less artifact settles definitely unsent (`NotSent`); Mode B's derived status moves (E0-04 §2a.5); H16's evidence settles a row-less transition. Its `artifact` is a txid, a state-transition hash or a funding step id (`registration/<draft>/funding`, `topup/<id>/funding`). DP1-02 then moves a registration row back to retryable, and the payment and top-up UIs clear their "may have been sent" or "will be sent" state. With E0-04's `LeaseChanged` and `LockProgress`. The payload record exists now (§3); the variant waits because `dw-ffi` maps `EngineEvent` one to one | E0-04 (P2), E0-13 |
| `NoticeCode` gains `DispatchRecordMissing`, `UnscopedDispatch` and `DispatchJournalUnavailable` | E0-04 (P2), E0-13 |
| `EngineEvent::DashPayNews{network, wallet_id, identity, events: Vec<DashPayEvent>, more}`: the OS-notification signal (§5 "news"). **Done (DP2-05):** on the `Platform` clock (≤ 4 Hz per session, trailing edge kept), after the flush's `Platform` changes; one per identity with news, at most `MAX_NEWS` (32) events in arrival order and `more` counting the rest. Hosts show one notification per event for up to 3, else one summary ("N new DashPay notifications"), skip it while the window is frontmost (the bell updates), honour the notifications toggle, and open the bell on a click; the bell (`events`) is the state behind it. Engine-side for `dw-ffi`; `dw-app` forwards it as `dashPayNews` | DP2-05, E0-13 |
| `EngineEvent::LeaseChanged{network, lease: LeaseView}` and `LockProgress{network, phase}`, engine-side until E0-13 | E0-04 (P2a), E0-13 |
| `EngineEvent::AppConnectProgress{network, wallet_id, request, step: ConnectStep, status: ConnectStepStatus}`: live progress for `app_connect_approve` (`Keys`, `Confirm`, `Send`, each `Active` then `Done`) and `app_connect_retry_send` (`Send`). Engine-side for `dw-ffi`; `dw-app` forwards it as `appConnectProgress` | 1.0 RC |
| m1's `SendError` gains `send.cancelled` for a contact payment that Lock refused (E0-04 §16.11). **Done (DP3-01):** m1 §2.7 lists it; dw-ffi's frozen `SendError` reports it as `send.prepared_tx_spent` | DP3-01 (P5 reuses it for M1 sends) |
| Tools ▸ Repair "Unrecorded asset locks" (E0-04 §6.5, §16.10 C9) gets a facade call; engine-internal until then | DP1-02 |
| **The error mapping**: one shared `From` impl per source into `PlatformError`, in `errors.rs`, for `PlatformWalletError`, `dash_sdk::Error`, `EngineError` and `VaultError` (§3.1), with `Internal{detail}` as the fallback. `EngineError::InsufficientCredits` (code `insufficient_credits`, from E0-01) maps to `platform.insufficient_credits`, the code hosts see from this facade. Every later task maps through these impls and extends them in place. **Done (E0-05, Contract-Version 5):** a locked or mixing-only vault, a missing credential and a watch-only wallet (`NoSecret`) are `platform.signer_unavailable`; DAPI that does not answer is `platform.unavailable`, `TimeoutReached` and the seed-binding deadline `platform.timeout`, a proof error `platform.proof_invalid`, a context-provider error `platform.context_unavailable`; persister and vault-store errors `storage`. | **E0-05** (W3): its `sync_now` is the first facade body that returns real library errors, and it lands before every DP task that does (ROADMAP E0-05 row) |

## 7. Decisions on DASHPAY §3.6

§3.6 is a sketch. Where it was ambiguous or contradictory, this contract decided as follows (review DW-E0-08 r1 agreed
with 1–21 and changed 5, 8, 9, 10, 12 and 16; the result is below):

1. **Every call returns `Result`.** The sketch has sync reads with bare return types, but a stub must return
   `platform.not_implemented`, and the finished reads need `network_not_open` and `wallet_not_found`.
2. **`check_username` returns `Result<UsernameCheck, NameError>`**, for the same reason. A bad label is still a
   successful `valid: false` result.
3. **`identity.*` has no calls of its own.** The sketch's identity calls return `PlatformError`, while the code table
   lists an `identity.*` domain. `IdentityError` is a leaf enum inside `PlatformError::Identity`, so the sketch's
   signatures stand and every domain can return `identity.keys_missing{purpose}`.
4. **`platform.*` reaches every domain.** Each domain enum wraps `PlatformError`, and `RegistrationError` also wraps
   `NameError` and `InvitationError`, whose refusals its own flows raise (§4).
5. **The m1 common codes** live in `PlatformError`, unprefixed. §3.6 does not list them, but m1 §4 makes them common
   to every domain.
6. **`CreditsError` has its own codes**: `credits.funding_insufficient{needed, available}` (duffs) and
   `credits.below_minimum{min}`, since a top-up spends duffs and `platform.insufficient_credits` is the wrong unit and
   the wrong copy. Top-up and withdraw gain quote calls, so the host can size the grant.
7. **`eligibility` takes `identity`.** The sketch's `eligibility(contact)` cannot answer `IsSelf`, `AlreadyContact` or
   `Pending*` without knowing which of the wallet's identities asks, and every other contact call takes it.
8. **`search_users`, `resolve_user` and `verify_scanned` keep the sketch's arguments**; their `relation` is relative to
   the main identity.
9. **The `contact.self` code's variant is `ContactError::IsSelf`**, because `Self` is a Rust keyword.
10. **`keys_missing{purpose}`** is typed as `KeyPurpose`, the enum `IdentityKeyInfo.purpose` uses.
11. **`FaucetAssetLock` is `{key, proof}` and carries no secret.** The faucet's proof API takes a public key, so the
    engine derives and keeps the key (`prepare_faucet_lock`). DP1-02 funds it through the invitation-claim path, not
    `FromExistingAssetLock` (§5).
12. **Records the sketch only names** (`SyncPassReport`, `FinishReport`, `ContestStatus`, `CostTable`, `TopUpOutcome`,
    `WithdrawOutcome`, `ActivityPage`, `AvatarCandidate` and the rest) are defined from DASHPAY §3.2–§3.5, §4 (the view
    models) and §5 (the feature catalogue). Their owners may extend them under the rule at the top of this file.
13. **The notices** listed in §3.6 are not added to `NoticeCode` yet (§6).
14. **The invitation calls are on `NetworkSession`.** The sketch puts them on the wallet-bound `DashPay`, but F18 takes
    a link before any wallet exists, and the vault is per network. Before a vault exists the link is a 0600 file that
    is sealed when the vault is created (item 56); `pending_invitations` and `forget_invitation` serve the replay and the dismissal
    (§2.9).
15. **`send_request` takes `scan: Option<String>`.** The sketch has no way to pass a `dapk` auto-accept proof from
    `verify_scanned` to the request (§3.1 `contacts.rs`: "dapk scan"). A stale id or expired proof is
    `contact.scan_expired`, and `contact.ineligible` carries its `reason`.
16. **`events` and `registrations` are async.** They read app.sqlite (a paged journal and the registration rows), which
    m1 rule 3 keeps off the caller's thread.
17. **`initial_profile` is an `InitialProfile`, not a `ProfileEdit`,** and its avatar must already have a URL.
    `ProfileEdit`'s avatar is an in-memory candidate id, which would mean nothing in a row restored after a restart or
    on another machine (§3.4), and an upload inside registration would add a third-party call to the funding flow.
18. **Bearer credentials are `BearerSecret`**, including `stash_invitation(link)` and `verify_scanned(text)`, which the
    sketch types as `String` (§3.8: never logged). Bindings pass them as bytes, errors never quote them, and `dwcli`
    reads them from stdin (§1).
19. **`StartupStatus` gains `IdentityUnsettled`** for §3.2's locked-vault bring-up, which none of the nine values
    named there covers.
20. **Records gain `unverified`**, which §2.2 rule 2 requires ("marked unverified") but the sketch does not carry.
21. **Refusal codes** §3.6 leaves open are assigned in §4, including `platform.broadcast_unknown` and
    `platform.cancelled` for E0-04's `MaybeSent` and `Cancelled`.
22. **`RegistrationStatus` says why a flow waits** (`waiting`, `holds_key`, `funds_committed`), so the resume UX and
    the one-prompt rule of §2.6 need no new field later; `failure` keeps a failed code's parameters.
23. **The records are split into the §3.1 domain files**, each with its own `impl DashPay` block, and re-exported by
    name, so parallel DP tasks do not conflict and a `pub` helper never becomes API silently.
24. **Byte payloads are base64 strings in JSON**, which fixes the JSON shape E0-09 prints and Tauri carries (a 5 MiB
    avatar would otherwise be about 21 MB of number arrays).
25. **The engine and SDK error mapping has one owner, E0-05**, the first task that returns real errors through the
    facade (§6; ROADMAP E0-05 row).

**From E0-04** (version 2 from its design review r1, findings 2 and 4; version 3 conformed to its design rev2 §16,
which is authoritative for this surface; version 4 to the final design at `723d9d3`, amendment 2, copying §16.5 and
§16.6 word for word in §4.1). E0-04 adopted this contract's names (`will_be_sent`, `GrantAction` with
`identity`, `DispatchState`'s four values, the `Unlock`/`Authorize` waits, `resolution`). A later E0-04 revision that
renames or reshapes them takes the next version bump:

26. **Lease handle.** `NetworkSession.begin_flow(wallet_id, flow, grants) -> lease id`, `end_flow(lease)` and
    `leases() -> Vec<LeaseView>`. A lease id is accepted only by calls of its wallet for a purpose it carries
    (`grant_invalid` and `needs_grant{purpose}` otherwise); the idle reaper ends a vault-key lease after 10 minutes
    (§1, §2.11). `FlowKind` is E0-04 §16.1's closed list; it has no `Discovery`, because the identity scan uses a
    grant, not a lease: `discover_identities` takes an `IdentityScan` grant id only, and a lease id there is
    `platform.grant_invalid`. The async `NetworkSession` calls take `self: &Arc<Self>`, the engine's receiver for calls
    that run on its runtime.
27. **Grant sizing.** `GrantRequest{max_duffs, max_credits}` in `RegistrationQuote`, `TopUpQuote` and
    `WithdrawQuote`, and `grant_request(identity, action)` for the writes without a quote; the engine charges no more
    than it quoted (§5).
28. **`RegistrationWait::Authorize`** ("Confirm to finish") for a flow that needs a new grant on an unlocked vault;
    a grant is required exactly for `Unlock` and `Authorize`, and a ChainLock-parked flow moves to one of them when it
    needs keys again (§5).
29. **Lease and grant codes.** `platform.needs_grant{purpose}`, `platform.lease_revoked{cause}`,
    `platform.lease_expired`, and `platform.grant_exceeded{purpose, needed, remaining}` (it had no parameters);
    `lease.locked` maps to `platform.cancelled`, an unavailable journal to `storage`; `lease_expired` is only for
    `end_flow` and the idle reaper, and an own key past `key_until` is `needs_grant` (§4 table). `RevokeCause`
    includes `WalletClosed`.
30. **`platform.will_be_sent{artifact}`**, distinct from `platform.broadcast_unknown{artifact}`: a committed artifact
    the engine will resend; never retried or discarded (finding 2). Both carry the artifact id.
31. **Retry, discard and `None` follow E0-04 §16.6 word for word** (§4.1; reviews DW-E0-08 r2 N-1 and N-2, r3 C-1).
    `dispatch_status` returns `Option<DispatchState>` with four values, and `None` means the engine has no entry.
    The host reads every `None` as unknown; only the engine's funding gates read an asset lock's `None` as never
    registered, and only with no entry, no marker and no tracked row matching the step (in Mode A by its txid, in
    Mode B by the draft's own funding key or the marker's). Version 3 promised a host-visible `Some(NotSent)` for a
    missing asset-lock or funding entry; that is withdrawn, because a tracked row that survives a journal loss would
    have allowed a second funding. `resume_registration` acts on any state; `finish_asset_locks` is not gated.
    `funds_committed` is §16.5 word for word (r3 C-2): a live `Unsent` entry is not committed.
32. **`DispatchResolved`**, the event payload for a provisional outcome that settles, with E0-04 §4.6's sources and a
    txid, state-transition hash or funding step id as its artifact; the `EngineEvent` variant and the three dispatch
    notices land with E0-04 P2 and E0-13 (§6).
33. **`holds_key`** is `LeaseView.own_key` with the lease `Active` or `AwaitingProof`, and its copy depends on
    `funds_committed` (§5, finding 3).
34. **`resolve_payment_lock` needs positive evidence for `NotSent`** (review r3 G-1, C-7): in this process
    `dispatch_status(txid) == Some(NotSent)`, or another transaction that spent one of the payment's inputs in a
    ChainLocked block and paid none of the contact's addresses; never "not found on chain or in the wallet".
    `LockResolution::Unknown` reads like `MaybeSent` and `None`, and the lock stays (§2.5).
35. **Names (DP1-03, versions 6 and 7).** `UsernameRule::NoDoubleHyphen`: dash-platform-queries' `is_valid_username` and
    the iOS register path refuse `--`, so the checklist does too. `set_main_name` and `main_name` are new: the main
    name is a per-identity pick in `dp_prefs` that sync never rewrites (#4978); a pick the identity no longer owns is
    skipped, not deleted. Review r1 (no surface change): `register_name` budgets a conservative fee bound per
    document transition (E0-04 §4.2 Q7, until DP1-06's cost table) plus the contest fund against the grant and the
    balance, and refuses before consuming the grant; a new contender needs a known join deadline; the
    oldest-name fallback uses DP1-05's acquisition times. Review r2: Platform is the only source of name state. A
    label is stored before its write only as a record that the write may be in flight; it is never owned, shown or
    pickable. Retries derive their kind from Platform's state at the time; any definitive answer (owned,
    contending, taken, locked, a closed contest) clears it, and a refusal also drops the library's provisional
    copy. Never the pick. On DP1-05 (R5): one main-name rule and one evidence filter, applied by `main_name` and
    `identities()` alike; every main-name row goes through DP1-05's writer. Review r3 (DEC-124): name visibility
    comes from one app-database read of the main-name rows per call, never the choices cache; a refusal for good
    moves a pending label to a refused row before it returns. Review r4 (DEC-129): the rows come from one SELECT, and
    the older snapshot is default-deny. Review r5 (DEC-138, version 7, superseding that default-deny): anything on the
    fallback path that looks like ownership evidence (the snapshot's marketplace rows, a retained pick) is as old as
    the snapshot, so the older snapshot shows no names and no main name, and `IdentitySummary` gains
    `names_updating: bool`, `true` exactly then, so the UI shows "updating". The markers govern the live list only.

**From E0-10b** (version 9, DEC-183, no surface change):

36. **Content-bound provenance.** `unverified` (§5) compares a digest of the content shown with the digest the
    verification record stores, not the record's presence: a replaced entity reads as unverified until its new content
    verifies, and pre-DEC-183 records (dw-appdb migration `trust_digest`) verify nothing. `contact_request` records
    (key `sender:recipient:$createdAt`, `provenance::contact_request_key`) follow the same model, so the contacts read
    model (DP2-01) checks content as well as the key. A `dpns_label` record binds the spelling shown and the owner
    (encoding `v2`; `v1` records verify nothing), so another spelling of the same normalized label, or the label
    shown for another identity, is unverified. Records are per network (each network's app.sqlite). The re-fetch also
    verifies contacts' cached profiles and the contact labels the read model reports (`Provenance::show_label`); a
    contact's identity has no record class. An `IdentitySummary`'s flag covers the names it shows, and an
    installation holding wallets from before E0-10b starts latched (migration `trust_digest`).

**From DP2-01** (version 10):

37. **The contacts read model** (§2.4). `ContactsPage` gains `updating: bool`: while a writer holds the wallet's
    state the last snapshot answers, and with none yet the page is empty, so the UI shows "updating", not "no
    contacts". `contact` and `pending_setup_count` are `platform.unavailable` then. Hosts re-query on
    `Platform{Contacts}`, `Identities`, `Payments` and the wallet's `HistoryChanged`. Rows flag `unverified` from the
    shown profile, the shown username (reported to the re-fetch with `Provenance::show_label`) and the requests the
    relation rests on, by content (item 36).
38. **User search, links and scans (DP2-03, version 11).** `search_users`, `resolve_user`, `my_user_link` and
    `verify_scanned` are implemented (§2.3, §2.4). `ContactError` gains `scan_unverified` (a scanned link or code
    whose username Platform does not give to it, as iOS's scanner refuses one) and `no_username` (`my_user_link` for
    an identity with no name). A `dapk` scan is kept as a session-lived key and expiry for the wallet that scanned
    it; `send_request` (DP2-02) reads it with the identities it names, signs the proof with
    `AutoAcceptProofSource::SignWithKey` without re-resolving the username, and spends the scan once sent, so a
    send refused before broadcast can retry. Only the bare contact form `dash:?du=&dapk=` is a contact code.
    Then (Sol r1): `ScannedContact.scan` became `code: ScannedCode` (`UserLink` or `AutoAcceptClaim{scan,
    expires_at}`), since a code's key cannot be tied to its identity by a scanner and its auto-accept is only
    claimed; a send claims its scan atomically (another is `contact.request_pending`) and spends it once it has
    signed, fail closed; scans begun before their wallet left keep no key, and the session's close drops them all.
    Each form drops one `.dash`, once. Then (Sol r2): a claim makes one proof (`proof_source` consumes it and
    returns the guard that spends the scan), and `ScannedContact.unverified` is the shown name's or profile's
    provenance, not the key's.

**From E0-04 P2b** (no surface change):

39. **Mode B under leases and call permits.** `register_name` accepts a lease id as its `grant`, as §1 promises
    every write; a vault grant id runs under a one-shot lease. Each library write runs under a call permit charged
    its quote. `dispatch_status` answers Mode B funding step ids (`registration/<draft>/funding`,
    `topup/<id>/funding`) by E0-04 §2a.5; `DispatchResolved` also fires for a sighting of the bytes in another wallet
    and for a resumable step whose call returned Ok. Repair's "Resolve stuck funding" is engine-internal
    (`NetworkSession::resolve_stuck_funding`) until DP1-02 gives it its facade call.

**From DP1-02** (version 14):

40. **Identity registration** (§2.2, "Done (DP1-02 …)"). The registration rows get real bodies:
    `registration_quote`, `start_registration`, `registrations`, `resume_registration`, `discard_registration`,
    `finish_asset_locks`, `prepare_faucet_lock` and `start_registration_past_unknown_funding` (DEC-197). New:
    `RegistrationStatus.name_failure` and `profile_failure`; `RegistrationWait::FundingUnknown` and `NeedsFinish`;
    `RegistrationError::InProgress { draft }`, `NotSynced` and `FundingUnknownRecent { draft, wait_secs }`; the codes
    `registration.coins_locked`, `registration.coins_changed`, `registration.funded_elsewhere`, `registration.funding_cancelled`,
    `registration.not_synced` and `registration.funding_unknown_recent`.

**From DP2-02** (version 15, DEC-195):

41. **Contact requests, eligibility and the key upgrade** (§2.4). `eligibility`, `send_request`, `accept_request`,
    `ignore`, `unignore` and `enable_dashpay_keys` are implemented. `Eligibility` gains `ContactCannotReceive` (the
    contact has no DashPay keys, so no request can reach it); E0-13's bindings regenerate for it.
    - **Quotes are bounds, charges are measured (DEC-195).** Platform meters an IdentityUpdate's and a
      `contactRequest`'s fee against its live state, so no client can know the charge before the broadcast; the fee
      table's `identity_update` is an admission floor, never charged. `CONTACT_REQUEST_CREDITS` and `KEY_UPDATE_CREDITS`
      (`flows.rs`) are the bounds the balance and the grant are checked against, and the acceptance is charged ≤ quote,
      measured as the proved balance before less after, with no other write of the identity between (the per-identity
      lock). T2 measurement (testnet, 2026-10-11, credits): `enable_dashpay_keys` adding keys 4–5, quote 100,000,000,
      charged 61,330,100; `send_request`, quote 150,000,000, charged 94,048,500; `accept_request`, quote 150,000,000,
      charged 81,967,400 (DP1-06's cost table can start from these).
    - **One write lock per identity.** Every Platform write that spends an identity's credits or moves its revision
      or nonce holds it: contact requests and accepts, the key upgrade, DP1-03's name writes, and DP1-02's name
      and profile writes.
    - **Each flow signs with its own keys only.** The vault's PlatformOp grant names identity indices, not key ids,
      so the engine's identity signer carries the flow's key ids and refuses any other: `ContactRequest`, `Accept`
      and `AcceptAndPay` sign with the identity's first `HIGH` or `CRITICAL` authentication key that the vault
      holds, never `MASTER`;
      `EnableDashPayKeys` with `MASTER` and the keys it adds (dpp signs each added key with itself).
    - **A lease of another flow is `platform.grant_invalid`.** Each write names the flows whose leases it takes
      (`send_request`: `ContactRequest`; `accept_request`: `Accept`, `AcceptAndPay`; `enable_dashpay_keys`:
      `EnableDashPayKeys`); a lease without a credits budget is `platform.needs_grant{credits}`, one with less left
      than the quote `platform.grant_exceeded`. Each write runs under a call permit charged the quote from the
      lease's credits budget (item 39), and signs only through the permit's signer: a write that fails before it
      signs anything ends the permit `Cancelled` and the quote goes back; once a signature is out the quote is kept
      whatever the outcome (fail closed), so a lease id carrying one quote pays for one write that signed.
    - **Refused before the grant is redeemed:** eligibility, the balance against the quote, a flow with no key to sign
      with (`identity.keys_missing`), and a scan within 60 s of its expiry (`contact.scan_expired`).
    - **`RequestOutcome.request`** is the request's `$createdAt` (ms), as the journal's request kinds (§5).
    - **A grant is redeemed only while the vault holds a key the write signs with** (Sol r1–r3). The redemption is
      the authority: dw-vault `redeem_grant_holding_key` checks the write's candidate keys (its flow's enabled ECDSA
      authentication keys at the flow's levels, in id order: a document key, or for the key upgrade the master key)
      and redeems the `PlatformOp` grant in one section under the guard of the vault's record writes. No candidate
      held, the wallet's seed included, is `identity.keys_missing` with every grant left unused. A wallet removal
      takes the same guard to delete the seed: one that came first is that refusal; one that starts during the
      section waits until the grant is redeemed, the key still held, and the grant is then used. A Lock ends every
      grant (E0-04), so one in between refuses the redemption. Earlier, before a scan's expiry check, each
      candidate is asked in turn through the grant without using it (`grant_identity_key_matches`, a yes-or-no
      answer that signs nothing); that check is advisory. A lease id, redeemed already, is checked by its permit's
      signer (`can_sign_with`); a refusal drops the permit before any signature, so its quote goes back.
    - **No signature is made after its seed is deleted** (Sol r3). Every deletion of a seed from the live vault
      (`wipe_wallet_secret` on removal, `delete_wallet_secret`, and a recovery's replacement of the vault, whose old
      file it keeps on disk) first waits for every vault operation still running and keeps new ones out until the
      seed is gone, holding the vault's operation gate exclusively as Lock does (a wipe or delete without ending the
      epoch; a recovery ends it anyway). A vault signer reads the seed only inside an operation, so one that read it
      releases its signature before the deletion; while the seed is absent, one that starts finds none and signs
      nothing, as do signers that can no longer be issued. What the vault hands out (a revealed phrase or
      masternode key, a discovery's scan key, an auto-accept key) is the caller's once released and signs no write
      here; removal ends the discoveries first (DP1-05). A signature made before the removal may still broadcast
      after it, until E0-04 P3's dispatch fence: the residual below, as for Lock. No seed is replaced in place
      (Sol r4): `store_wallet_secret` refuses a wallet that already holds different records
      (`vault.wallet_secret_exists`, checked and written under the record-write guard, nothing written), so a new
      seed under an id goes in only after one of these deletions; the same records again only re-seal them. The
      vault does not bind wallet ids to seeds: the engine stores a seed only under the id it derives from it, and
      keeps the one the vault holds (a concurrent import of the same seed that stored first, perhaps with another
      derivation flag, included).
    - **E0-04's lease rule follows this one** (E0-04 amendment 3): a lease of another flow, passed to a write that
      names its flows, is `platform.grant_invalid`; `platform.needs_grant` only when no grant or lease carries the
      purpose.
    - **Residual (accepted, E0-04 P3):** Lock stops new signatures; a write already signed when Lock lands may still
      broadcast until E0-04 P3's dispatch fence (§4, the Lock reading). So may one signed before a wallet removal
      deleted its seed. DP2-02 builds no fence of its own.
    - **Residual (accepted, Sol r4):** wipe and delete keep the vault's epoch. When the same seed is imported again
      with no Lock between the removal and the import (same seed, same epoch), a signer issued before the removal
      and a grant not yet redeemed work again, with no fresh unlock. A Lock in between, or a recovery (which ends
      the epoch), ends both.
    - **Residual (accepted, Sol r5):** an `accept_request` that adopts our request already on Platform signs
      nothing and returns `Ok`, so its call permit ends `Sent` (E0-04 P2b's `finish(ok)`) and the quote stays charged
      to the lease's credits budget though no Platform credits were spent. Conservative: the lease pays for at most
      one write either way.

**From DP2-04** (version 16):

42. **Private details** (§2.4). `set_private_details` is implemented, and `contact`'s `publish_state` can now be
    `Published`. New: `ContactError::DetailsTooLong { bytes, max }` (`contact.details_too_long`); E0-13's bindings
    regenerate for it.
    - **What Platform holds is recorded as a digest.** app.sqlite `dp_contact_info` keeps, per (wallet, identity,
      contact), SHA-256 over a domain and the details' DIP-15 encoding; no plaintext. Details read `Published` when
      their digest equals the row's. A publish that landed writes the row, and so does each read of the identity's
      documents; a contact Platform holds nothing for loses its row, and so does a contact no longer established.
      `.dwbackup` does not carry the table (dwbackup-v1 §3.1): a restore rebuilds it from the read. `contact` reads
      the rows from memory (§1): each wallet's are loaded in the background on its first read, which signals
      `Platform{Contacts}` for the identities that have any (until then `publish_state` reads `Local`), and every
      record and forget writes through.
    - **The read (a settle).** A settle requires a verified seed binding: first the vault's prompt-free DashPay
      crypto must derive the wallet's own account-0 xpub (platform-wallet `verify_seed_binds`), checked in every
      settle, whatever a contact-crypto drain reported; a failed check changes nothing, and a proven mismatch makes
      the wallet's startup `SeedBindingUnverified` (noticed once). The check needs the wallet's BIP44 account 0
      (desktop creates a wallet from a seed with it, `WalletAccountCreationOptions::Default`); a wallet without it
      never settles. Then the engine fetches the identity's `contactInfo` documents
      (`$ownerId`, ordered by `$updatedAt`, pages of 100, at most 1,000 counted as Platform returns them, parsed or
      not) and opens each with that crypto. One deadline, 30 s, covers the check, the fetch and the opens; it and the
      session's close are checked before each open, the deadline again after the last open and before the apply phase.
      Past it the settle fails with `platform.timeout` and applies nothing. The apply phase (the details saved with
      each established contact and their `dp_contact_info` rows: local writes only, bounded by the established
      contacts, no network) runs to its end under the lock once it has started within the deadline. A document whose keys the wallet does not hold or whose seal does
      not open is skipped, with a warning; so is one whose plaintext does not decode, as the library skips it. A
      locked vault, a failed fetch, the deadline, or documents of which none opens fail the read, which then changes
      nothing and never guesses `Published`. A settle runs in the background (a bring-up or an unlock does not wait
      for it) after each bring-up of a wallet with an identity and after each unlock drain, under the identity's write
      lock (held across the read, so an edit of the identity waits for it), and applies Platform's details to each
      established contact. A record that changes, with or without the details, signals `Platform{Contacts}` so a host
      re-reads `publish_state`. That is how a restore gets its details back
      (acceptance: `recovery_tests::a_restored_wallet_gets_its_private_details_back`, with the vault unlocked at the
      bring-up, and locked until after it). A settle or an edit writes nothing of a wallet once it has left the wallet
      manager (a removal, an unload, a restore's rollback): each of their writes lands only while the wallet it read
      is still the manager's, and the wallet leaves only after the writes in flight have landed, so a removal's delete
      of its rows comes after them.
    - **Writes after a wallet's removal (DEC-210).** Any other app.sqlite write of a wallet still under way when the
      wallet is removed (a DashPay choice or preference, the journal written as the library stores a changeset, a coin
      lock, first-seen times) lands nothing either. The removal records the wallet (`removed_wallets`), committed before
      the transaction that deletes its rows; from then on an insert of a row of that wallet, in any table the removal
      clears and in its two settings scopes, is skipped, and, once its rows are gone, an update finds none.
      `add_receive_request` and a new registration flow then fail (`storage`). If that delete fails, or the record
      cannot be written, an import of the wallet in the same session deletes the rows the removal left before its first
      write, and is refused (`storage`, "the removal of wallet … could not be finished") while it cannot; an open that
      forgets a record deletes them first too, and keeps the record while it cannot. A removal that could not write the
      record leaves its rows to an import in a later session (residual). The record lasts until an import of the same
      wallet (a seed, a watch-only xpub, a restore), which takes it out before its first write (an import that then
      fails to register the wallet records it again), or until an open of the network's `app.sqlite` while no other
      instance of it is open, in this process or another (DEC-210 (3b)). Each open instance holds a shared lock on
      `app.sqlite.lock` for its whole life, a job a closed session left running included; an open forgets the record
      only if an exclusive lock on that file is granted at once, and otherwise keeps it. The lock file is named after
      the database, so each has one name: an open refuses (`storage`) a database or lock file that is a symlink, not a
      regular file, or a file with a second hard link, a name starting with `file:` (which SQLite reads as a URI), and
      an open whose database or lock file changed between its check and its use; symlinked directories above the
      database are fine, since they lead to the same lock file. Imports, restores and their rollback, removals, and the
      open and close of a wallet run one at a time per network within a process (the engine's wallet lifecycle lock,
      taken after the operation's admission and before the wallet's barrier, discoveries and private-details fence), so
      a wallet is never recorded as removed while it is registered, and two imports of the same seed run one after the
      other. `.dwbackup` never carries the record (dwbackup-v1 §2.3). **Residuals (accepted, DEC-210 (5) and (3b)):** a
      write of the removed wallet still under way when the same wallet is imported again lands among the new import's
      rows; an insert that is skipped shows in the log only as "no rows" (`raise_setting`) or as a held index
      (`adopt_registration_lock`); on a file system whose advisory locks are not kept per open file (an NFS emulation of
      `flock`), an open in the same process forgets the record while another instance is open; a long restore holds the
      wallet lifecycle lock until its last bundle is done, so a removal or another import waits for it; and two
      processes on one network directory are kept apart only by the record and the lock file, not by the wallet
      lifecycle lock, which is per process. Renaming, moving or bind-mounting the database file while an instance is
      open gives it a name with another lock file (SQLite does not support moving an open database either), and deleting
      or replacing `app.sqlite.lock` after an open has returned leaves that instance's lock on a file later opens no
      longer see; the app never removes the lock file itself. On Windows only a final symlink is refused: hard links are
      not counted, file identities are not compared (std has no file id there), and other names of one file (an 8.3
      short name, a trailing dot, `::$DATA`) lead to another lock file.
    - **An edit of published details needs a grant.** The library's DashPay pass applies Platform's `contactInfo` over
      local details on every pass (remote wins), so a local-only edit of a contact Platform holds details for would
      go back silently. It is `platform.needs_grant{credits}` and the edit is not saved. Re-saving the same details
      needs no grant. With no record for the contact (Platform held nothing at the last read, or no read succeeded),
      an edit without a grant first reads Platform when the vault is prompt-free, so details there (another device's
      first publish too) are known before the edit is let through; that read applies them, as any read does.
      **Residual (accepted):** when that read cannot run or fails (vault locked, offline), the edit is saved, `Local`,
      and the library's next pass may put Platform's details back over it. **Residual (accepted):** the read runs on
      every such edit of a contact that has no published details, under the identity's write lock, so an edit can
      take up to the read's 30 s deadline.
    - **No publish at the second contact by itself.** Details deferred below two contacts publish with the next edit
      that has a grant. Follow-up (a later Contract-Version): publish every deferred contact's details at once when
      the second contact is established, from one grant.
    - **A stale record.** With a grant, details count as already on Platform only when the contact shows them and
      the record matches; a record left over from before another device's edit does not skip the write.
    - **A failed write.** One that signed nothing (`Cancelled`) puts back the details shown before the edit, since
      the library saved the edit first; with nothing recorded the edit stays, `Local`. One that signed may still land, so it is read back: details Platform holds are `Published` and
      recorded. Otherwise (other details, or the read-back failed) the edit stays, `Local`, with the write's error,
      and the identity is read again 60 s later, up to 5 tries (a try while the vault needs a prompt reads nothing),
      then at the next bring-up or unlock: details that landed late become `Published` without another write, and
      details that did not are replaced by Platform's. **Residual (accepted):** these retries are not merged, so
      several failed writes of one identity each schedule their own.
    - **Refused before the grant is redeemed:** `contact.self`, `contact.details_too_long` (the engine's cap is
      DIP-15's plaintext limit, 2031 bytes encoded; dwcli keeps its 256-byte argument caps), a contact that is not
      established (`invalid_argument`), a watch-only identity (`invalid_argument`, no new surface), no DashPay keys
      (`contact.ineligible{NoDashPayKeys}`), the balance below `DOCUMENT_10K_CREDITS`, no document key the vault
      holds (`identity.keys_missing`), and more than 1,000 `contactInfo` documents
      (`platform.not_implemented{call}`, see below), or a failed fetch of them. A lease of another flow is `platform.grant_invalid`. `PrivateDetails` signs
      with the identity's first `HIGH` or `CRITICAL` authentication key, never `MASTER` (item 41).
    - **Residual (accepted): `acceptedAccounts` is empty.** platform-wallet writes an empty list and never reads the
      field. Routing is unaffected. A `contactInfo` is encrypted to its owner's own keys, so only the owner's devices
      read it, and a contact pays to the xpub in the owner's `contactRequest` (account 0,
      `register_external_contact_account`). DIP-15 defines `acceptedAccounts` as the contact's account references the
      owner accepted; desktop uses account 0 only. iOS goes through the same rs-platform-wallet call, so it also
      writes an empty list. Android's dash-wallet has no `contactInfo` yet (a TODO in `IdentityRepository.kt`; it picks
      a request by timestamp). The cost: a document another client wrote with accepted accounts loses them when
      desktop rewrites it.
    - **Residual (accepted): the newest document wins.** Another device's later edit of the same contact replaces
      ours, at the next read here and at the library's next pass.
    - **Residual (accepted): the digest is unsalted.** A row's digest of short details could be matched by guessing,
      but wallet.sqlite holds the same details in plaintext next to it.
    - **The library's publish is not bounded.** platform-wallet's `set_contact_info_with_external_signer` fetches and
      opens every `contactInfo` document the identity holds before it writes, with no cap or deadline of its own.
      The engine reads them first, within the read's cap and deadline, and refuses a publish over 1,000 before the
      grant is redeemed. **Residual (accepted, DEC-206):** documents added between that read and the library's own
      fetch are still read without a bound, under the identity's write lock; that fetch only reads documents owned by
      the wallet's own identity. A bounded publish API in platform-wallet closes it at the next fork bump. A publish costs two fetches, and a failed one's read-back a third.
    - **T2 is pending tDASH.** `private_details_tests::t2_testnet_private_details` (ignored,
      `DW_DP204_TESTNET_FIXTURE`) is written. Fixture wallets A and B stay read-only, and C has one contact (A), so the
      run needs a new wallet D, an identity with DashPay keys funded with tDASH. D asks C, C accepts, and C publishes
      details for A and D (charged ≤ quote); the same details again send nothing; and C restored into a fresh engine
      shows them `Published`. It waits on pasta's tDASH, alongside DP1-02's testnet registration.
43. **Notifications (DP2-05, version 17).** `events`, `unread_count` and `mark_read` are implemented (§2.6) over E0-06's
    journal, with no new table: read state is `dp_events.read_at`, which `.dwbackup` already carries and wallet removal
    already deletes. `PlatformChange` gains `Events{identity}`, and `EngineEvent` gains `DashPayNews` with the public
    const `MAX_NEWS` (§6); the rules are §5's "the feed" and "news".
    - **Historic is the catch-up boundary's**, not "before the first completed sync": an event whose authoritative
      time predates the wallet's boundary is stored read and never news (DASHPAY §2.7). A seed restore therefore
      makes no news for the history it replays, and a `.dwbackup` restore none for the rows it imports.
    - **Pages walk an index.** `events` reads `dp_events_page` (`wallet_id, identity, id DESC`; app.sqlite
      migration `V2026101303`) from the cursor down, so a page reads the rows it returns and the ignored ones it
      skips, never the identity's whole journal. An index only: `.dwbackup` classification is unchanged.
    - **A mark is the admitted wallet's.** `mark_read` (and `ignore`'s mark) writes under DP2-04's per-wallet write
      fence, holding the wallet it was admitted for: a removal, an unload or a close waits for a mark in flight,
      and a mark that outlives the wallet fails with `wallet_not_found`, so a reimport's restored rows stay unread.
    - **A journal write is its wallet's.** E0-06's writer journals a library changeset for the wallet as the store
      call began: if the wallet's removal (or a restore's rollback) overtakes it before its rows are written, it
      writes none and makes no news, even into the same wallet imported again. The check is made with app.sqlite
      held, after the removal's rows are gone and before any readmission. A removal whose app.sqlite delete then
      fails has still moved the wallet on once it left the wallet manager, so such a write is dropped then too.
      A restore's rollback that keeps the wallet (keys it attached to a watch-only wallet) drops such a write's
      rows too; a watch-only wallet has no identities, so no DashPay changeset is in flight there.
    - **News only from inserted rows.** The tap's journal write reports the rows it added; nothing else (a read, an
      import, a replay) produces news, so a restart cannot announce again what a previous session announced.
    - **Hidden contacts** are not filtered (DASHPAY §3.5 journals nothing for hide or unhide; iOS's
      `DashPayContactsNotificationProducer` and `DashPayNotificationsReadState` never consult `isHidden`). **Ignored
      senders** are a local mute: the library stops ingesting their requests, `ignore` marks their unread events read,
      and `events` leaves their rows out until `unignore`.
    - **Closed (wave 6, 2026-12-12): a restore's names no longer count unread.** A name journaled before its
      marketplace time is known, once the wallet has a catch-up boundary, is stored read (DEC-114 (4)'s residual,
      which the public-testnet T2 run and both device panels saw as old registrations under "New").
    - **A restored contest watch** (closed by DP1-04). `dp_contest_watch` travels in `.dwbackup`; the watch, not
      the name snapshot, journals its `ContestWon`, aged by the resolving block, so an old win a restore finds is
      stored read like any history (item 45).
    - **Residual (accepted): an ignored sender's late row.** The library stops ingesting an ignored sender's
      requests, so no new row comes from them; one that did (a journal write that had failed before the ignore)
      would count unread while `events` leaves it out, until a `mark_read(u64::MAX)` or the next `ignore`.
    - **Cadence.** `MAX_NEWS` caps one event, not a time window: a steady stream can bring up to 4 `DashPayNews`
      a second per identity, and §6's "up to 3, else a summary" is per event.
    - **Residual (accepted): a payment is not news here.** An unread `PaymentReceived` counts and shows in the bell,
      but the OS notification is M2's `NewTransactions` one, with no contact name; DP3-02 added `counterparty` to
      the records, and the notification is unchanged (item 47).

**From DP1-06** (version 18):

44. **Credits: refresh, the cost table, top-up and the low-credit levels** (§2.1, §2.8). `refresh_balance`,
    `cost_table`, `top_up_quote` and `top_up` are implemented; new: `pending_top_ups`, `resume_top_up`,
    `resolve_top_up`, `TopUpState` (with `ConsumptionUnknown`), `PendingTopUp` (with `consumption_unknown`),
    `CreditLevel` and `IdentitySummary`'s `credit_level`, `balance_as_of` and `balance_stale`, `CostTable`'s
    `protocol_version`, `top_up_fee` and `empty_credits`, and the codes `credits.coins_locked` and
    `credits.top_up_pending{txid}`. E0-13's bindings regenerate for them; dwcli gains `identity top-up-pending`,
    `identity top-up-resume` and `identity top-up-resolve`. The withdrawals stay stubs (DP6-02).
    - **The cost table is the network's.** It prices the SDK's protocol version (Platform's proved metadata raises it
      from the seed floor) with that version's `FeeVersion`: the documents through Drive's own document cost
      estimator (`drive::drive::document::cost`, the one wasm-sdk exposes), every field present at its maximum size;
      the key upgrade as the IdentityUpdate fee plus 2 × 1,792 bytes of key
      storage; the top-up fee as dpp's `IdentityTopUpTransition` minimum. The estimator follows protocol version 14's
      insert methods and refuses older ones, so a network below 14 (testnet reported 13 until 2026-11-25) is priced at the first
      version it accepts, with the network's own fee version.
    - **A document's price is an upper bound, not the estimate** (review Sol r1). The estimator's storage and its
      exact processing (the fixed operations) are what Drive charges; the rest of the processing depends on the
      trees' depth, which the estimator takes from an assumed number of existing documents (1,000 by default) and
      which it estimates within a factor of two (Drive's own test). The price therefore assumes every tree the
      document writes holds 2^48 entries (an AVL tree that deep holds more than 2^33, beyond any DashPay contract's
      size) and doubles the estimated part. A test asserts the price is at least the estimate at 1,000, 1,000,000,
      2^32 and 2^48 entries for each document and every known protocol version. At protocol versions 9 to 13 the
      prices are 139,638,280 (`contact_request`), 222,187,240 (`profile_update`) and 230,453,000 (`contact_info`);
      from 14 (DashPay v2's profile payment-address fields, DIP-33) `profile_update` is 228,255,720, and from 15
      (DashPay v3) `contact_request` is 145,293,000. At 13 these stood against estimates at 1,000 entries of 99,314,660, 118,437,540 and 129,768,820. Measured on Drive at protocol
      version 13 (each document at its largest, 64,000 inserts of fresh owners and index values into one contract),
      the dearest single insert was 103,078,900, 133,172,080 and 146,105,500 (a tree rebalance; the trend at 64,000
      was 100,279,600, 121,522,880 and 135,218,840): above the default estimate for `profile_update` and
      `contact_info`, below the price for all three. The write grants' caps stay (150,000,000 per request, 300,000,000
      per document) and cover the prices. No price is an engine constant; the engine's constants
      are sizes (the key bytes) and counts (ten actions for Low). T0: a change of any fee field used changes the
      table. The write paths' grant bounds (`flows.rs` `CONTACT_REQUEST_CREDITS`, `DOCUMENT_10K_CREDITS`,
      `KEY_UPDATE_CREDITS`) stay as they are, and a test asserts they cover the table at every known protocol
      version. Measured charges are below the table: `send_request` 94,048,500 against 139,638,280,
      `enable_dashpay_keys` 61,330,100 against 98,301,600 (testnet, item 41).
    - **The low-credit levels are Android's** (`CreditBalanceInfo`), with the price from the table: `Empty` below one
      of the dearer of a contact request and a profile update, `Low` at or below ten. The UI's copy is Android's
      (DASHPAY F8): Low "Your credit balance is low" / "Top-up your credits to continue making changes to your
      profile and adding contacts"; Empty "Your credit balance is fully depleted" / "You can continue to use DashPay
      for payments but you cannot update your profile or add more contacts until you top up your credit balance";
      buttons "Maybe later" / "Buy Credits".
    - **A top-up keeps no table of its own.** Its state is the library's tracked `IdentityTopUp` asset lock and the
      dispatch journal's funding step (E0-04 P2b): identity `i`'s top-ups fund under `topup/<i>-<k>/funding`, `k` the
      first step the funding gate admits. A step that funded a lock (`Sent`), one whose marker stands over nothing
      sent (a crash before its signature) and one Repair resolved are passed; one read `MaybeSent` or `WillBeSent`
      refuses the top-up with its code, so a funding whose outcome is unknown is never repeated; one read `NotSent`
      is funded again under the same step. A `topup/` step matches only the locks its own funding call signed (its
      `signed_lock` records), never another top-up's lock under the same key, across restarts too; P2b's earlier
      refusal of `topup/` steps is lifted for steps under an `IdentityTopUp` key.
    - **One lock, one top-up; only a proof settles a lock** (Sol r1). While a top-up lock of the identity pends, a
      new top-up is `credits.top_up_pending{txid}`. A lock pends while it is out or proved and not applied, and also
      when a top-up of this wallet funded it and the library holds it `RecoveredFromChain` (final, Platform's
      consumption unknown: a restart lost the apply, or Platform answered "already consumed"). Only Platform's proved
      apply settles a lock (the library marks it `Consumed`, and the dispatch journal records it settled, below); the "already consumed" answer is unauthenticated, so
      it reads `ConsumptionUnknown`, concludes nothing and hides nothing, in this process or after a restart (the
      library marks the lock `RecoveredFromChain` when it can get its ChainLock proof, and otherwise leaves it as it
      was, still pending). A lock is the wallet's own top-up's when its funding step's `signed_lock` record names
      it; the journal keeps those records for good (a `Sent` step is never compacted, so a wallet's removal keeps
      them too). Such a lock pends, `consumption_unknown`, until a proved apply (`resume_top_up` or Finish) or
      Platform's proved state shows it used, which the background check of `restored_locks.rs` and the user's
      `resolve_top_up` read. Both are recorded in the dispatch journal's `top_up_settled` table (schema 8, keyed
      by wallet and lock, never deleted), and so is a lock of the wallet's own the library holds `Consumed` without
      a record yet (one applied before the table existed, or whose record failed): the library's `Consumed` mark
      lives in `wallet.sqlite`, which a removal erases, so a wallet removed and imported again would otherwise read
      every past top-up back `consumption_unknown`, each blocking. A lock recorded settled is settled whatever its
      status (the library's live advance may overwrite `RecoveredFromChain`). A recovered lock no top-up of this
      wallet funded (a restore reads every earlier top-up back from the chain) is historical: settled, neither
      pending nor blocking. Finish offers every lock the library does not hold applied to Platform, settled ones
      too (asking spends nothing; a lock Platform had not taken credits the identity), counts an unproved "already
      consumed" as `still_pending` for a pending lock, and counts a settled one only when Platform applies it
      (another answer, such as a cached refusal of the same transition, counts nothing, as `pending_top_ups` lists
      nothing for it). Until the dispatch journal is read no recovered lock can be told apart: the quote, the
      top-up, the pending list and the resolution are `platform.unavailable` (the host retries; review L5, before
      the top-up looks at its step, which would otherwise read `MaybeSent`), and Finish counts every recovered lock
      as the wallet's own (fail closed). The apply builds
      nothing: `FromExistingAssetLock` signs only the proof, with the lease's funding signer taken before the funding
      call charges the budget, under a plain call permit. The identity's write lock (item 41) is held from
      before the grant is redeemed to the apply (Finish and resume read the lock again under it), so `credits_added` is the proved balance after less the one read before, with no other
      write of the identity between.
    - **Restart at any point loses nothing and funds nothing twice** (T0, `topup_tests.rs`): a crash before the
      funding marker leaves the step unused, and the next top-up funds under it; one before the funding signature
      passes its step; one after the lock is tracked leaves it pending (`resume_top_up` waits for its proof and
      applies it); one before the apply leaves it proved (Finish or resume applies it); one after Platform took it
      reads `ConsumptionUnknown`, with the credits added once, and pends until Platform's proved state settles it. A vault Lock before the
      funding refuses the call with nothing funded; one after leaves the lock pending (`NotApplied`), and a new
      grant resumes it. These scripted crashes keep the fake library's state; a storage-backed fake keeps its locks
      in the wallet's own store, so its restarts read them, their identity index and a `RecoveredFromChain` mark
      back from `wallet.sqlite`, and a false "already consumed" stays pending and blocking across a restart until
      Platform's honest apply credits the lock once.
    - **The grant is redeemed last.** The quote's refusals, the step's, and the grant's funding cap (read without
      redeeming it, as a registration does) come first, so a refused top-up leaves the grant usable (Sol r1).
    - **The balance shown follows the spending** (Sol r1, `balances.rs`). Every credit-spending write (a name, a
      contact request or accept, the key upgrade, a profile, private details) marks its identity's balance spent
      and, once its write lock is released, refreshes it in the background (proved, stored with its block time);
      each DashPay pass the engine runs, and a pass every 60 s while SPV runs, refresh every stale balance: spent
      since its refresh, or neither refreshed by this process (its clock) nor stored by Platform (its block time) in
      the last ten minutes, so a clock ahead or a stalled chain does not refetch it forever. A refresh clears a
      spend only with a balance whose block time is at or after the spend's end by this machine's clock (a node a
      block behind answers the balance before it; Platform may have none); a failed refresh leaves it stale.
      `IdentitySummary.balance_as_of` and `balance_stale` show how fresh the balance (and so `credit_level`) is, and
      each mark and refresh sends `Platform{Identities}`, so the host reads the flag again. A background refresh
      holds neither the session nor its gate; `close` aborts and awaits them before the wallets unload, and none
      starts after.
    - **Residual (accepted):** the quote's credits subtract `top_up_fee`; Platform's charge is metered at execution
      (T3 measures it; item 46 corrects what this said about it). `credits_added` reports what was added. A lock Platform took
      whose "already consumed" the library cannot prove final stays pending until its ChainLock lets the library
      mark it and the user resolves it. A machine clock behind Platform's by more than a write's round trip can
      clear a spend with the balance before it; the next refresh past ten minutes corrects it. A user's resolution of a lock Platform had not taken hides it from the
      pending list and the top-up check, not from `resume_top_up` or Finish. No proved query of a lock's
      consumption exists to settle it without the user.

**From DP1-04** (version 19):

45. **The contest watch (DP1-04, version 19).** `contest_status` is implemented (§2.3) and the engine watches the
    wallet's own contests until their vote resolves (`contest_watch.rs`, not facade). No surface or schema change: the
    rows are E0-07's `dp_contest_watch`, the outcomes E0-06's `Contest*` kinds through `ChangesetTap::journal`.
    - **Rows.** `register_name` (and the registration flow's name step through it) writes one when Platform shows
      the identity contending, with the end it learned; each pass also adopts every open contest the library holds
      (`contested_dpns_names`) with no row, end unknown, in the spelling of the identity's `contested_name` row when
      it folds the same (the library keeps the folded label). One row per contest however the two race (one
      transaction, DPNS's normalized compare); a registration clears an `unplaced` streak. `last_state` keeps what
      the watch last saw: `open`, `won:<ms>:<since>`, `unplaced:<since>`. Nothing repopulates the library's open
      contests on a seed restore, so a restored wallet's contests are watched only through rows a backup restored.
    - **Outcomes** (DASHPAY §3.5): from `get_contested_dpns_vote_state`'s winner, as both mobile apps map it: this
      identity → `ContestWon`, another identity → `ContestLost`, `Locked` → `ContestLocked` (nobody gets the name,
      now or later at this pin; no outcome returns the contest fund; another name can be requested), `NoWinner`
      (Drive stores it only for a poll with no contender) → `ContestLost`. No winner while the identity is among
      the contenders is still voting, and so is an open poll's full page of 100 contenders (a contest allows
      1,000) that does not list the identity: it may be on a later page, so the row is asked again each time it is
      due. A resolved poll lists every contender (Drive answers its stored result, whatever the limit). A poll whose
      complete list lacks the identity (resolved, or open and short of a full page), or no poll at all, is no
      outcome (`contest_status` refuses it with `invalid_argument` unless the label is watched); such a row stops
      being watched after a day, with no event. The event's age is the time of the
      block that resolved the poll (authoritative), so catch-up silence applies: a restore that finds an old outcome
      stores it read.
    - **After an outcome.** A loss or lock is journaled, then the label leaves the library's open contests and the
      row goes. Only the watch journals `ContestWon`: the tap's name path stores a watched label's
      `UsernameRegistered` read and journals no win of its own, whichever comes first (the marketplace may list a
      name before its name-state row and before the watch asks), so a win's age is always its resolving block. A
      win is journaled at once; the row stays (`won:<ms>:<since>`, no further query) until the library lists the
      name; the watch asks the marketplace loop for a pass at most every 10 minutes meanwhile, and stops waiting
      after a day (a later listing is a plain `UsernameRegistered`). The event's ref is
      `label@ends_at` with the row's stored end, so a retry names the same event; the journal write comes first, and
      a failed write is retried at the next pass (the dedup key makes it one row).
    - **Cadence and budget.** The supervisor (E0-05) runs a pass for every wallet right after the loops start (a
      contest that ended while the app was closed shows at once), after a wallet is brought up while SPV runs, and
      when `register_name` writes a row; then when the next row is due: every 10 minutes while its end is unknown
      or more than an hour away, every minute from an hour before the end to an hour after it, every 10 minutes
      after that, a won row every minute (no query); at most one pass a second, however it is asked for. No rows, no
      timer. A pass makes one vote-state request per due row (one page), in turn, at most 16 rows per wallet (the
      longest unchecked first, the rest next pass), and one end-date request (one page of 100 polls, the
      soonest-ending from an hour ago on) while a due row's end is unknown; a row whose end is past that page keeps
      the 10-minute cadence. It has 20 s.
      `PlatformCadence.contest_ending_soon` now only speeds the marketplace loop (m1-engine item 8).
    - **Not before a bring-up.** A wallet with no catch-up boundary yet (a restore whose pass would come before its
      first bring-up here) is not watched and arms no timer; its bring-up re-arms the watch, so an old outcome a
      restore finds is stored read.
    - **A pass is its wallet's.** Its reads are unfenced; every write (the row, the journal, the open contests)
      holds DP2-04's write fence for the wallet object it read, with the tap epoch read under it, so a pass that
      outlives the wallet (removed, or reimported) writes nothing, and a removal waits for one in flight. A removal
      also ends the wallet's pass and forgets its schedule.

**From the live testnet run** (version 20):

46. **A held funding runs the bring-up again; the top-up quote errs low (dw-tdash B2, B5, version 20).**
    `RegistrationWait::Startup` is new; no other surface change.
    - **The wedge.** On testnet a registration waited at `Network` for over 10 minutes with SPV caught up and DAPI
      answering: the session's bring-up had ended `PartialNoIdentity` (the created-here budget of 3 s overran, or
      the library's own outcome), and nothing in the session ran it again, so only a restart freed the flow. A
      wallet whose bring-up Platform's proof of no identity (7 days) had skipped held its registrations at `Sync`
      the same way, restarts included.
    - **The hold.** Once SPV has synced, a bring-up running or ended without the seed's identity indexes
      (`Starting`, `WaitingForNetwork`, `NotRun`, `PartialNoIdentity`, `DiscoveryFailed`, `IdentityScanIncomplete`) holds a funding at
      `Startup`, never `Network`. A registration run waits there in the run with its lease, polling every 5 s, as it
      waits at `Sync`; a run that does not wait (Finish transfers) parks. `IdentityUnsettled` still parks at
      `Unlock`. `top_up` held there is `platform.unavailable`.
    - **The rerun.** Each poll of a run waiting at `Startup`, each `top_up` held there, and each read of a
      registration no run drives that the hold shows at `Startup` (`registrations`: the host prompts no resume until
      the hold lifts) asks the session's supervisor (E0-05) to run that wallet's bring-up again, in the background. The first request runs it at
      once; later ones only once 30 s, then 1, 2, 4 and 8 minutes, then every 10 minutes, have passed since the
      last request, for as long as flows keep asking and the outcome keeps holding them. Nothing runs while SPV
      is stopped (the next start brings every wallet up and the schedule starts over), for a wallet without
      keys, or while a bring-up of the wallet runs; an outcome that answers ends the schedule. A rerun gets the
      library's 20 s budget even for a wallet created here (nothing waits for SPV then), and it runs the
      discovery whatever Platform proved before: the funding needs this session's answer (Restore rule 1). Its
      outcome is recorded as any bring-up's; `Notice{DashPayStartupIncomplete}` only when it differs from the
      outcome the rerun was asked for.
    - **The quote errs low.** `top_up_fee` is Drive's `calculate_min_required_fee` for IdentityTopUp: what a lock
      must hold before Drive processes the top-up (50,000 duffs plus the top-up's base cost: 50,500,000 credits at
      protocol version 13), not the fee charged. T3 on testnet (protocol version 13) funded a 1,000,000-duff lock:
      Platform charged 7,897,240 credits and added 992,102,760, against a quote of 949,500,000. So
      `TopUpQuote.credits` is an estimate below what a top-up adds as far as measured (T3 now asserts it), not "at
      most"; nothing proves the metered charge stays below `top_up_fee`. `credits_added` reports what was added.

**From DP3-02** (version 21):

47. **Contact payments: attribution, activity and the frequent strip (DP3-02, version 21).** `contact_activity` and
    `frequent_contacts` are implemented (§2.5); history and transaction records carry `counterparty` (§6). No surface
    change in the facade; m1's `TxRecord` gains the field. `attribution.rs` (not facade) builds it; the notes are in
    `docs/design/DP3-02-notes.md`.
    - **Attribution (DIP-15).** A record is a contact's when its output pays an address of a DashPay account: one
      of `identity`'s receival accounts with that contact (a receive record: *from* the contact) or one of its
      external accounts (a send record the wallet funded: *to* the contact). The pools a wallet holds always cover
      what it detected, so a received payment is attributed after a restore even when its coin was spent. A send to
      an external address past the resident pool (a restore regrows external pools only to the gap) takes the
      library's word: its `Sent` payment entries for the txid, when they name exactly one (identity, contact) pair
      and the transaction has exactly one unattributed payee record and no output to any DashPay address the wallet
      holds (else the entry may name that output, such as one paying the wallet's own other identity, not the
      payee). Anything else stays unattributed.
    - **Shared addresses.** A script DashPay accounts of two sides hold (two contacts', or a receival and an
      external one) is nobody's, and so is every address of two sides' accounts on one xpub (the same first
      address), even past where one pool reaches: their outputs stay unattributed in history, activity and the
      strip, and the library's word is refused for their transactions. The library's word is also refused for the
      pair of an external account on a shared xpub, for any output, so a payment past both pools stays unattributed
      too. A contact chooses the xpub it gives us, so it can derive another contact's addresses or our receival
      ones.
    - **Not attributed:** a payment between two identities of one wallet (a SendToSelf), mixed or foreign-funded
      debits (`Other`), coinbase, CoinJoin mixing, denominations and collateral, and Platform transfers. A CoinJoin
      Send (mixed coins paying a contact) is attributed like any send. The history text search does not match contact
      names.
    - **One source.** Activity and the strip read the same attribution as history, so the three agree. A sent
      activity amount sums the transaction's outputs to the contact (no fee, no change).
    - **Cursor.** 64 characters, `[0-9a-f]` plus the direction: a tag of the query (15 hex digits of SHA-256 over
      the identity, the contact and the filter), the block time (9 hex digits; unmined: after every block time), the
      txid's first 39 hex digits, `s` or `r`. A cursor of another query (identity, contact or filter) is
      `invalid_argument`, as a malformed one is, except with probability about 2^-60; an accepted one pages the
      current query from that position, so it shows nothing of the other query. For an unchanged set of payments
      pages never repeat or skip an item (unless two same-time, same-direction txids share their first 156 bits,
      infeasible in chain data).
      A payment that lands meanwhile shows on a re-query; one mined between pages, a block whose time is earlier
      than the cursor's, or a reorg can move an item across the cursor (re-query from the first page on
      `HistoryChanged`). Unmined items sort by txid, not first-seen.
    - **The strip** counts one per transaction and direction; an unmined payment counts as now. Its contacts are
      `contacts`' established and not hidden ones.
    - **Residual (accepted):** a restored send whose address is past the pool and whose library entry is not yet
      rebuilt (the DashPay pass after a restore) shows no counterparty until the pass; the host re-queries on
      `Platform{Payments}`. The OS notification for a payment is unchanged (M2's `NewTransactions`). The strip
      rebuilds the view (pools, payees) and walks the window's history on each call: O(wallet), in memory.

**From DP3-01** (version 22):

48. **Contact payments (DP3-01, version 22).** `payment_lock` and `resolve_payment_lock` are implemented (§2.5),
    `FlowKind` gains `ContactPayment`, and `TxDraft` pays a contact (§6; m1 §2.7, §2.7.1). Decisions in
    `docs/design/DP3-01-notes.md`.
    - **The draft.** `set_contact_recipient` checks offline: both ids, not the identity itself (`contact.self`), an
      identity of the wallet, an established contact or a pending incoming request ("Accept and pay"; any other
      relation is `invalid_argument`), its channel not `Broken` (`contact.channel_broken`), no lock
      (`contact.payment_locked`), the amount as m1. `estimate` plans a P2PKH placeholder, the length of every
      DIP-15 address, counted as leaving the wallet: the fee is the payment's.
    - **`prepare`.** In order: the contact again (now established: a pending request is
      `contact.ineligible{PendingIncoming}`), the grant's vault check, the contact crypto, the plan, the lease, the
      `Payment` charge of amount plus fee (`send.grant_exceeded`), then the reservation of the contact's next address
      (`DashPayView::reserve_payment_address`, the pinned library's; E0-11 is retired), swapped into the planned
      output, then signing. A refusal before the reservation takes no address. A contact payment is always leased:
      a lease id must be an `AcceptAndPay` or `ContactPayment` lease with a `Payment` grant (else `send.grant_invalid`);
      a plain `Payment` grant becomes a one-payment `ContactPayment` lease. So the dispatch fence hands it off, a lock
      before the hand-off is `send.cancelled`, and a definitely unsent attempt leaves its tombstone. The reservation
      drains queued contact crypto through the lease's, else the wallet's background crypto; with crypto queued and
      neither, `send.vault_locked` before the grant is redeemed.
    - **The address.** The session keeps the reserved address per contact and every later `prepare` to it, of any
      draft, reuses it (after `send.no_peers`, `send.broadcast_rejected`, `send.cancelled`, `abandon`, or a failure
      after the reservation) until a broadcast may have handed it out (accepted or unknown). A second prepared
      payment whose address went out is `send.prepared_tx_spent`.
    - **One at a time.** While a first broadcast to a contact is under way, every other payment to it is
      `contact.payment_locked{txid}` (`payment_lock` stays `None` until an unknown outcome locks it). Broadcasts of
      one prepared contact payment run one at a time, each through its settlement of the lock (D24).
    - **The record.** A first broadcast writes the payment's `dp_payment_lock` row (pair, txid, inputs, the address it paid), synced
      against power loss (a `synchronous=FULL` commit, D27), before the dispatch fence can hand it off; a failed write
      or sync refuses the hand-off (`storage`, the payment still prepared,
      its address with the contact), and another payment's row refuses it as `contact.payment_locked{txid}` and
      becomes the contact's lock in memory: a row is never replaced by another payment's. A definitely unsent first broadcast and an accepted one drop
      the row (D23).
    - **The lock.** An unknown outcome sets the lock in memory (the row is there already, written again with the
      payment's inputs for `resolve_payment_lock`'s conflict evidence after a restart) and signals
      `Platform{Payments}` and `Platform{Contacts}`. The locks load with the wallet's identity choices: every row
      becomes a lock, and a loaded lock with positive evidence (as `resolve_payment_lock`'s) is settled at once;
      an unload keeps the rows. `set_contact_recipient`, `estimate`, `prepare` and a first broadcast refuse a
      locked contact; a repeat broadcast of the locking transaction proceeds, and its acceptance clears the lock,
      as `resolve_payment_lock`'s `Sent` or `NotSent` does. Only a different contact is unaffected.
    - **Records.** The note is the transaction's message; a contact payment adds no address-book entry and writes no
      library `PaymentEntry` (the library's own pass rebuilds those from history; DP3-02 attributes the payment).
    - "Accept and pay" needs no new call: one `authorize_set`, one `begin_flow(AcceptAndPay)`, `accept_request`,
      then `prepare` and `broadcast` with the lease; `prepare` refuses until the accept established the contact.
49. **The DashPay status (BL-153, version 23).** `status` is implemented (§2.1); `PlatformChange` gains `Startup`.
    Decisions in `docs/design/BL-153-dashpay-status.md`.
    - **Inputs.** The bring-up's outcome and named identity, the vault's seed index (watch-only), `identities()`'s
      main entry (the same read, live or snapshot), the main identity's temporary-name row, the wallet's
      `dp_registration` and `dp_contest_watch` rows, the bring-up markers (`dashpay.created_here`,
      `dashpay.no_identity` within its 7 days) and the sync tracker's caught-up state. A failed read fails the call.
    - **With an identity on file** (the list's main one; while the list is a snapshot showing none, the bring-up's, else
      the newest finished flow's): `Registering{draft}` while a flow that creates that identity (not one funded by an
      existing identity) is short of its name step's end (`Draft` … `NameRequested`), its name step has not failed,
      and it has not failed for good; else `ContestPending` while, on a live read, the identity shows no name but its
      temporary one and has an open contest (a watch row not won, or a `Contested` flow whose label the library still
      lists as an open contest; the flow's label first, else the watch ending first; `ends_at` `None` until the watch
      read it); else `Ready{main}`. The bring-up's outcome does not matter then.
    - **Without one:** `NoIdentity{WatchOnly}` for a wallet without keys; `Registering{draft}` for the newest flow that
      creates its identity (not `ExistingIdentity`-funded, no name error), short of `Done`, not failed for good (a
      failure that is not retryable, or a row this build cannot read, is); `NoIdentity` when, on a live read, the
      bring-up said `NoIdentity` or a marker establishes the absence, with `WaitingForSync` while SPV is not caught
      up; else `StartupIncomplete{startup}` (a snapshot proves no absence).
    - **`Platform{Startup}`.** Sent when a wallet's outcome or named identity changes (the startup map's writes), so
      hosts re-read `status` and `sync_status`; a write that changes neither sends nothing. A status that relied on
      Platform's proof of no identity also sends one at the proof's expiry. The contest watch sends
      `Platform{Names}` when it learns a contest's end or drops a watch that stayed unplaced for a day.
50. **Profiles (DP4-01, version 24).** `profile`, `profile_limits` and `update_profile` are implemented (§2.7);
    `PlatformError` gains `Profile(ProfileError)` with `profile.too_long{field, length, max}`, `profile.empty`,
    `profile.conflict{current}` and `profile.unsupported_contract` (§4), `ProfileEdit` gains `baseline`, and the
    facade gains `ProfileField` and `ProfileBaseline`. Decisions in `docs/design/DP4-01-profile.md`.
    - **Edits against a baseline (D23).** An edit carries what the user saw; a profile changed on Platform since is
      `profile.conflict` with Platform's, so another device's edit is never overwritten unseen. The baseline is the
      profile itself, not a revision: the library caches no revision, so `profile` has none to give. An edit that
      matches Platform already is `Ok`, whatever its baseline.
    - **The contract guard (D21).** Before a write the engine fetches Platform's DashPay contract (one proved
      query per write) and writes nothing when its `profile` type has a property the bundled one lacks or types
      otherwise.
    - **Document keys (D22, all DashPay document writes).** A contact request, an accept, a `contactInfo` and a
      profile are signed with a key that may sign that document now, as the library picks one: unbound or bound to
      DashPay or that document type, not group-bound, not expired, not disabled, a key with no budget or expiry
      first. The pre-redemption check uses the same rule, so a key that may not sign is `identity.keys_missing`
      with the grant unused, not a signed transition Platform refuses.
    - **The limits** are the bundled DashPay contract's (`load_system_data_contract`, latest), with the built-in
      25 / 140 only if a property lacked a `maxLength`; no fetch, so §1's "until the contract is fetched" never
      applies.
    - **A replace, not the library's merge.** platform-wallet's profile update merges the edit onto Platform's
      document and cannot clear a field, so the engine puts the whole document with the SDK call the library's own
      write uses, carrying the fields the edit does not own.
    - **Contacts' profiles every pass.** The library refreshes a contact's profile at most once an hour. The engine
      sets the cached entries' check time to 0 in memory at session open and whenever the tap stores a contact
      profile checked since (a pass that fetched), in a task behind the pass's own write, so the next pass fetches
      them again: a contact sees an edit within two passes. A wallet opened mid-session is expired as it opens.
      Cost per pass: a proved profile query per 100 contacts of each own identity, and the library's store of each
      such identity's entry with an `Identities` signal. Follow-up: an upstream setting for the window.

**From DP1-08** (version 25):

51. **Whether an identity's names are known (DP1-08 D23, version 25).** `IdentitySummary` gains
    `names_check: Option<NamesCheck>` (`Pending`, `Failed`), so a host never says "no username" for an identity whose
    names the library has not fetched. The library holds no names for the identities a restore or a discovery found
    until a DPNS pass fetches them; a pass skips an identity whose names it could not fetch and still succeeds; and
    stored names may be stale after a pass was cut off before a restart. So no pass outcome settles it: the engine
    asks Platform, per identity whose `main_name` is `None` (by this row's rule: a refused or still-contested label
    is no name), whether it owns any DPNS name (`dpns_domain_states_for_identity`, the `records.identity` index,
    which the protocol rewrites on a purchase or transfer; at most one document, a 10-second budget).
    - **In the background** (DP1-08 D27): a wallet's check is a task of its own, never awaited by the Platform
      supervisor, so a slow Platform delays no bring-up, unlock or readmission. One check per wallet runs at a time;
      triggers while it runs make exactly one more follow. It asks four identities at a time, all its questions within
      20 seconds; an identity unanswered by then is `Failed`, never nameless. Each check asks first the identities
      whose last question never ended, then those whose last one ended longest ago (D31), so a few slow identities
      cannot keep the rest unanswered. Checks start only while the supervisor runs: none starts after `stop_spv` or a
      close has stopped it (D32).
    - **An answer for a removed or unloaded wallet is dropped** (D28): each check asks for the wallet's generation,
      which a removal or an unload raises, so a wallet imported again starts `Pending`. A failed restore's rollback
      raises it again once the wallet is out of the manager (D33).
    - **Nameless** (`None`) once Platform answered that it owns none. The answer lasts for the session; a wallet
      closed and opened again asks again. A name registered elsewhere after that answer shows when the DPNS loop
      loads it (its 600-second interval); until then the identity reads nameless.
    - **`Pending`** until Platform has answered, and while the wallet owes the recovery's names pass (DP1-05, queued
      by a restore's bring-up or a discovery; one cut off before a restart is owed again): that pass asks when it
      ends (and is not asked again right after). An identity a bring-up stores without one is asked when that
      bring-up ends.
    - **`Failed`** when the question failed or ran out of its budget, or Platform said the identity owns a name the
      library has not loaded (the DPNS loop fetches it, and then `main_name` is set). The engine asks again every
      minute, on a timer of its own, until Platform says it owns none or a name shows.
    - Nothing is asked while Platform is off (`--no-platform`) or before the bring-up: the check stays `Pending`.
    - Set only while `main_name` is `None`: a name is evidence on its own. `names_updating` (the older snapshot) is
      unchanged and independent. `my_user_link` is `platform.unavailable` while it is set.
    - **`Platform{Names}`** is sent when an identity's check changes, as an answer writes no changeset.

**From DP1-09** (versions 26 and 27):

52. **The quote's available amount (DP1-09 D5, version 26).** `RegistrationQuote` gains `available_duffs`: for
    `CoreBalance` funding, the funding account's auto-selectable coins (`spendable_of`, the coin snapshot's set),
    which `start_registration` compares with `total_duffs` before it writes a row
    (`registration.funding_insufficient{needed, available}` carries the same figure); 0 for other funding. Read when
    quoted, so it may differ at the start; the start's check decides. Hosts show "You need at least N" only when it is
    below `total_duffs` (DP1-08 D18's follow-up). The quote's other fields are unchanged.
53. **Whether a run drives the row (DP1-09 D26, version 27).** `RegistrationStatus` gains `running`: a driver runs
    the flow now (its task, or "Finish transfers"; `FlowState::running`), and `waiting` is what that run waits for.
    When false, nothing moves the row until `resume_registration` or "Finish transfers" claims it, and an unfinished
    row's `waiting` is `idle_wait`'s first missing piece. A done row reads `None`, and so does a failed one unless it
    is `Awaiting` (§2.2 `waiting`: it keeps `FundingUnknown`, `Network` or `ChainLock` for its outstanding step). A parked
    run has ended, so it reads false. `holds_key` cannot tell the two apart: a run on an unlocked vault signs with the
    vault's key and never holds one of its own, and a run past the InstantSend window has dropped its own. Hosts
    offer Continue for `Authorize`, and for `ChainLock` or `Network` only when `running` is false. An orphan funding
    step (empty `label`) reads false and takes no resume.

**From DP1-10** (version 28):

54. **Stuck top-up fundings (DP1-10 D3, version 28).** `stuck_top_up_fundings` is new (§2.8): the `topup/` funding
    steps whose dispatch state is `MaybeSent` or `WillBeSent` and that have not settled. `top_up` refuses every later
    top-up of such an identity with `platform.broadcast_unknown{artifact}` (`platform.will_be_sent` for `WillBeSent`),
    but nothing listed the steps,
    so after a restart a host could not show what blocks the identity nor offer Tools ▸ Repair for it without
    guessing step names. `resolve_stuck_funding` already accepts these steps (DP1-06). No error code and no other
    record changes.

**From DP3-04** (version 29, no surface change):

55. **The money-move trust gate (DASHPAY §2.2 rule 5; `docs/design/DP3-04-trust-gate.md`).** Once the fallback latch
    is set, money waits for its payee's data to verify against SPV. Public signatures, record shapes and error codes are
    unchanged.
    - **Subjects.** A contact payment's `prepare` (its "Accept and pay" too): what the contacts row of the payee
      shows unverified (§2.4 `contacts`: the cached profile, each request the relation rests on, the shown
      username). A `top_up`: the identity and its keys. A registration has no subject.
    - **`Enforcing`** (tests and H-09; the trusted-only toggle off): every unverified entity is re-fetched in its own
      trust scope, every 3 s for up to 60 s (plus one fetch's blocking lookups); a fetch that used only SPV-verified quorum keys and equals what the
      library holds is recorded (`dp_trust_verified`), and the money moves once nothing is unverified. Otherwise
      `platform.context_unavailable`. A re-fetch refused as a quorum-key mismatch is `platform.trust_mismatch` at
      once. A registration's or top-up's funding is held while `TrustProvider::writes_wait` (masternode sync not
      done): a registration waits `Sync`, a top-up is `platform.context_unavailable`, as while SPV is behind.
    - **Degraded** (the default, DEC-168): one round of re-fetches of the unverified entities, 10 s (plus one
      fetch's blocking lookups), records what verifies; a mismatch is `platform.trust_mismatch`; otherwise the money moves (rule 5 suspended).
      The trusted-only toggle moves the money with no re-fetch.
    - **The paying account, in every mode.** Whatever the mode, the toggle or the latch, a payee whose paying
      account was built from another request than their current one (a rotation the library has not rebuilt
      yet) is `platform.context_unavailable`, and a
      DashPay sync is started so the library queues the rebuild a retry needs (design D12, D25; at the wait a
      queued rebuild of the account exempts it, not after the reservation). At the wait nothing is taken; after
      the reservation the address is dropped. An account with no stamp is refused the same way, in every mode,
      Degraded and the toggle included (since DP3-04b, item 58; before it they paid on a missing stamp): the
      library's store keeps the stamp, so an account is unstamped only before its first rebuild after the upgrade,
      after a crash between a rotation's re-key and its rebuild, or when its stamp's write was lost. A payment to a
      contact whose account was built before the upgrade is refused until a DashPay pass completes, offline included
      (design D28).
    - **Where.** `prepare` checks the contact's payment lock, then runs the gate, both before the coin fence and the
      grant: a refusal redeems no grant, takes no address and holds no other send of the wallet. A vault Lock during
      the wait ends it (`send.vault_locked`); a payment lock written during it is found by the plan
      (`contact.payment_locked{txid}`). After the reservation, under `Enforcing`, a re-check gives what became unverified
      meanwhile (the payee replaced, its name landed) one 10 s round of re-fetches and refuses what still does not
      verify (`platform.context_unavailable`, `platform.trust_mismatch`); the address is kept only once it passed,
      so no later `prepare` pays one taken from unverified data, and an address kept while rule 5 did not apply is
      not paid under `Enforcing` (a new one is reserved). The re-check reads the address with the request it checks:
      one no longer in the payee's paying account (a rotation rebuilt it from a new request) is
      `platform.context_unavailable` and not kept, in every mode, with or without the latch (design D21, D25; under
      Degraded and the toggle the re-check fetches nothing, it only reads the account). A reused address another payment's broadcast claimed
      during the re-check, or a fresh one displaced meanwhile by another payment's address given back unsent, is
      `send.prepared_tx_spent`. `top_up` runs the gate after its journal check and before the identity's write
      lock, an identity the wallet lacks refused first (`identity.not_found`).

**From DP5-01** (version 30):

56. **The link stash (DP5-01 D1–D24, version 30).** `stash_link`, `stashed_links`, `take_stashed_link` and
    `forget_stashed_link` are new
    (§2.9), with the records `StashedLink {id, kind, stashed_at, expires_at}`, `StashedLinkKind {payment, contact,
    invitation}` and `TakenLink {Link(BearerSecret), Invitation}`; `stash_invitation`, `pending_invitations` and `forget_invitation` are implemented on the same stash.
    The stash is not a vault record (§2.9 used to say `invitation/<id>`): one sealed file per link beside the
    vault, so a link arriving while the vault is locked is sealed at once and `destroy` and the no-key states are
    unaffected. `pending_invitations` lists invitations only. A payment or contact link is taken once; an invitation
    is never handed back, and DP5-02's claim reads it inside the engine by its id. Once a vault exists no link is kept in
    plaintext: one with no key to seal to is `platform.signer_unavailable`, and plaintext a failed or interrupted seal left
    shows as the vault status's `unsealed_links` until an unlock or stash call seals it (DP5-01 D26–D31). No new error code.

**From DP4-02** (version 31):

57. **The avatar pipeline (DP4-02 design, D1–D41, version 31).** `prepare_avatar`, `avatar_upload_available`,
    `upload_avatar` and `avatar` have bodies (§2.7), and `update_profile`'s `Set{candidate}` publishes the candidate's
    URL, hash and fingerprint. The toggle is two new calls on `NetworkSession` (it is per network, not per wallet):
    `load_contact_pictures` (sync, from memory) and `set_load_contact_pictures(on)` (async). Upload stays
    `avatar.upload_unconfigured` until B1. No error code and no record changes.

**From DP3-04b** (version 31, no surface change):

58. **The paying account's stamp is stored, and a missing one refuses in every mode (item 55;
    `docs/design/DP3-04-trust-gate.md` D28–D30).** No signature, record, trait impl or code changes, so
    `Contract-Version` stays 31 (manager ruling, 2026-10-17, made at 29). Behaviour:
    - **New refusals under Degraded and the trusted-only toggle.** A contact payment whose paying account carries no
      stamp is `platform.context_unavailable` (at the wait nothing taken, after the reservation the address dropped,
      a DashPay sync started), as under `Enforcing` already. Before DP3-04b these two modes paid it. This happens
      once per contact after the upgrade, until a DashPay pass rebuilds and stamps the account (offline: until one
      completes), and after a crash between a rotation's re-key and its rebuild, or a lost stamp write.
    - **A rotated contact is payable.** The pinned `rs-platform-wallet-storage` (PastaPastaPasta/platform
      `dw/dp3-04b-pool-rotation`, fork migration 1 in its own history, design D32) retires the old pool's addresses when a contact's xpub changes,
      instead of failing the rebuild, and keeps them for history only: they are never paid. The stamp survives a
      relaunch.
    - **One sync per in-flight pass.** A refusal on the paying account starts no DashPay sync while a pass runs.

**From MG-05** (version 32):

59. **Masternode leases (MG-05 D4, D5, D8, D14, D19, version 32).** `FlowKind` gains `Voting` (one `Governance` grant),
    `MasternodeRegistration` and `KeyChange` (one `MasternodeOp{max_duffs}` grant each); `BudgetPurpose` gains
    `Masternode` and `Voting`. Decisions in `docs/design/MG-05-authorization.md`.
    - **`Masternode`** is charged as `Spend` is: a `TxDraft` prepared under a masternode lease charges the
      transaction's net debit (its foreign outputs plus the fee) to it at `prepare`, the fence moves the charge to
      the hand-off, and a definite `NotSent` or an `abandon` refunds it. An output to the wallet itself, a
      `FundNew` collateral, is not charged. `platform.grant_exceeded{purpose: Masternode, …}` names it.
    - **`Voting`** is never charged and lists no budget view, as `Crypto`. A voting lease holds a vote signer only:
      a `TxDraft` prepared under it is `send.grant_invalid`, and it takes no other grant (`platform.grant_invalid`).
      Each vote is a row-less fence artifact admitted only under a live voting lease; a lock before its hand-off
      refuses it.
    - **Ownership.** An output to a DashPay contact's address is foreign, not the wallet's (D19), for `Spend` and
      `Masternode` alike, and for the PSBT cap. `create_unsigned` writes no derivation record for it, and
      `analyze_psbt` does not count an input from one as signable.

**From MG-06** (version 33):

60. **The proposal fee's lease (MG-06 D10, version 33).** `FlowKind` gains `Proposal`: one `Spend` grant of the
    wallet, charged as `ContactPayment` is. The fee transaction (one `OP_RETURN <hash>` output of 1 DASH and P2PKH
    change) is a `TxDraft` prepared under it: its net debit, the `OP_RETURN` value plus the fee, is charged at
    `prepare`, fenced at the hand-off and refunded on a definite `NotSent` or an `abandon`. Any other grant kind is
    `platform.grant_invalid`. A resend of a saved fee (`Governance.submit_proposal`) takes no lease. Decisions in
    `docs/design/MG-06-proposals.md`.

**From DP6-01** (version 34):

61. **The Identities page (DP6-01, version 34; `docs/design/DP6-01-identities-page.md`).** `identity_detail` is
    implemented, and `refresh_identity`, `refresh_identities` and `find_identity` are new (§2.1), with the records
    `IdentityRefresh{identity, failure_code}`, `FoundIdentity` and `FoundBy` (`Id` | `Name{label}`, tagged `kind`).
    No new code: refusals are `identity.not_found`, `invalid_argument` and the shared `platform.*` mapping. A
    refresh folds keys and revision only (D2: the library's `refresh_identity` replaces the balance without its
    block time and persists no keys) under the identity's write lock (D3). A lookup is read-only (D6). The main
    identity's restore rules are DP1-05's, unchanged (D8): `dp_main_identity` survives a restart and a `.dwbackup`
    restore; a restore from the phrase alone starts at the lowest index. `set_main_identity` and every name-pref write
    (the main-name pick included) write no changeset, so they signal themselves (`Platform{Identities}`, plus
    `Platform{Startup}` for the main identity; D15). A refresh stores the keys before the revision and fails `storage`
    with the old revision kept (D16); `refresh_identities` fails as a whole when the wallet or the network goes (D9);
    a found identity's names count in `unverified` (D7).

**From DP6-02** (version 35):

62. **Withdrawals (DP6-02 D1–D12, version 35).** `withdraw_quote` and `withdraw` are implemented; new: `withdrawals`,
    the records `Withdrawal` and `WithdrawalStatus`, `WithdrawOutcome.withdrawal`, and the code
    `credits.withdrawal_out_of_range{min, max}` and `credits.withdrawal_landed{artifact}`. E0-13's bindings regenerate for them; dwcli gains
    `identity withdraw` (with `--quote-only` for the quote) and `identity withdrawals`. Decisions in
    `docs/design/DP6-02-withdraw-credits.md`.
    - **Platform's figures.** The range is Drive's structure check at the network's version (`min_withdrawal_amount`,
      plus the Core fee from structure v2, up to `max_withdrawal_amount`), raised so the payout clears Core's P2PKH
      dust threshold. The reserve is the larger of dpp's `calculate_min_required_fee` (400,000,000 credits at every
      known fee version) and a bound on the metered fee (the withdrawal document at Drive's estimate, doubled as the
      cost table's, the threshold-signing charge and 20,000,000 credits of identity operations), which a test holds
      under the minimum at every version. `expected_duffs` is dpp's `try_into_asset_unlock_base_transaction_info` on
      the document Drive writes.
    - **The key.** A CRITICAL ECDSA TRANSFER key, never OWNER (Platform refuses an OWNER key with an output script of
      the user's choice). The transition is dpp's `try_from_identity` with the SDK's choices; a test holds its bytes
      equal to the SDK's call.
    - **Unknown outcomes.** The document id is fixed by the nonce and the script (Drive's entropy), so a failure after
      signing reads it back; `broadcast_unknown{artifact}` names it. There is no journal row: the host reads
      `withdrawals` before it offers another withdrawal.
    - **Executed, and the nonce (DP6-02 D24, review r1 m1–m3).** A withdrawal is executed only on a proved balance at
      least the amount below the one read under the identity's lock, or its document read back with the amount; a
      refusal is read back too. The nonce is never the SDK cache's: the session's next withdrawal of the identity
      first reads the unconfirmed one's documents back (`credits.withdrawal_landed` when one went through), then
      signs at its nonce while Platform's nonce rule would take it, so at most one of them executes; at a nonce
      signed more than once only the document counts. `Withdrawal.credits` is `Option` (`None` when the document's
      amount does not read).

**From DP5-02** (version 36):

63. **The invitation claim (DP5-02 D1–D26, version 36).** `invitation_status` is implemented (§2.9), and
    `start_registration` runs `Invitation{link_id}` funding. No signature, type or §4 code changes; §3's listing
    gains `impl InvitationNet for SdkInvitations`, the crate-private network seam of the invitation checks. Decisions
    in `docs/design/DP5-02-invitation-claim.md`.
    - **Start.** Refused, before a row is written: a wallet with an identity (`invitation.already_has_identity`), a
      link that is `Claimed`, `Expired` or `Invalid` (`invitation.claimed`, `.expired`, `.invalid`), a contested
      label without `contested_allowed` (`name.unavailable_for_invite`), and credits the invitation's funding
      does not cover (`registration.funding_insufficient{needed, available}`, in duffs). The quote's duffs are 0
      but `lock_duffs` (§2.2's `RegistrationQuote`); a grant with `max_duffs` 0 gives the lease no funding signer,
      so the flow signs no Core input; a grant with duffs, or a lease issued with a funding signer, is refused
      (`platform.grant_invalid`), at the start and at every resume; "Finish transfers" never runs an invitation row.
      The row's `funding` stores the link id, the inviter's identity and the identity the claim creates, never the
      link.
    - **The claim.** `Draft → KeysPrepared` waits for the identity discovery and the trust gate, not for SPV: a
      wallet with no coins and no sync claims. `KeysPrepared → IdentityRegistered` is the library's
      `claim_invitation`, under the identity step's permit, after the same wait: the claim's own identity at the
      row's index is adopted (a restored row, or a claim whose answer was lost), never another the seed made there
      (that one fails the row `invitation.already_has_identity`, not retryable, before the call, link kept), nor an
      answer naming another identity (`internal`, not retryable); a link gone from the stash fails
      `invitation.expired`, not retryable; a sealed link while locked waits for Unlock; a lock consumed and not by
      this seed's keys fails `invitation.claimed`, not retryable (another device, or the inviter's reclaim), once
      the engine's own lookup finds no identity there or one with other keys (a failed lookup waits; our keys there
      are adopted, with no second claim); a stale
      islock before the ChainLock waits for it. Then DP1-02's name and profile steps, unchanged.
    - **The link** stays stashed until the identity is recorded, then is deleted; `invitation_status` reads
      `Expired` after that.
    - **The request to the inviter.** An invitation with an inviter passes `ProfileCreated` and sends DP2-02's
      contact request to them, under the registration's lease (its `PlatformOp` grant counts the request's
      credits), before `Done`. Our request already on Platform, or a contact already, counts as sent; a refusal
      known to repeat is logged and the row ends `Done`; the network waits.

**From DP5-03** (version 37):

64. **The claim screen's engine follow-ups (DP5-03 D7, D8, D11–D13, D24, version 37).** Decisions in
    `docs/design/DP5-03-claim-screen.md`. No §4 code changes.
    - **The opt-out (D7).** `RegistrationFunding::Invitation` gains `request_inviter`. `false` stores no inviter in
      the row's funding: the quote counts no request credits and no request step runs.
    - **The row's invitation (D8).** `RegistrationStatus` gains `invitation: Option<RegistrationInvitation>`, set on
      a claim's row: `link_id`, the `inviter` the request goes to (none with the opt-out or without an inviter), and
      `request_failure`, the code of a request refused for good (its row still ends `Done`). The UI reads the row
      of a link before its `invitation_status`, so its own claim reads in progress, not `Claimed`.
    - **Discard (D11).** `discard_registration` refuses a claim row (§2.2's row) once its identity is recorded and
      until `Done`, and once its identity step released a signature, unless a refusal proved the claim did not land
      (`invitation.already_has_identity`, `invitation.claimed`): the claim may have consumed the link, and a
      discarded row would leave that identity unowned.
    - **The resume grant (D20).** New `registration_resume_grant(draft)` (§2.2): a claim row's grant from the row,
      so a claim that landed without its answer resumes (the invitation's quote refuses it as `Claimed`).
    - **The stash's holds (D12).** A claim row's start holds its link in the stash (§2.9) until the row ends: the
      identity is recorded (the link is deleted, as before), the row fails for good (at any step), or it is
      discarded; a hold another wallet's open claim of the same link names stays. A held entry is not removed by
      its time to live, the 16-link eviction, a duplicate's drop, `forget_stashed_link` or `forget_invitation`; a
      stash full of held entries refuses a new link. A hold without its entry is swept at load, and the bring-up
      lets go of every hold no open claim row names (rows that ended while the process was gone, removed
      wallets).
    - **Duplicate keys (D13).** Platform's refusal of the claim's keys as already used by an identity
      (`DuplicatedIdentityPublicKeyIdStateError`, or its basic form from protocol versions before 7) fails the row
      `invitation.already_has_identity`, not retryable; so does Platform's replay refusal of the claim's own lock
      (`IdentityAssetLockStateTransitionReplayError`: the same claim refused before, its answer lost; D24). While
      the wallet keeps a claim row failed for good with that code, a claim's start, of any link, is refused
      `invitation.already_has_identity` before a row is written (D24): the seed has an identity the discovery has
      not recorded, as DP5-02's identity check refuses once it is. Until the wallet holds an identity,
      `discard_registration` refuses that row (`invalid_argument`): discarded, it would free its index for the next
      claim, which Platform refuses and charges again.

**From MG-04b** (versions 38 and 39):

65. **The shared masternode's lease (MG-04b §6.3, D18, version 38).** `FlowKind` gains `SharedMasternode`
    ("Shared masternode"): one `MasternodeOp{max_duffs}` grant of the wallet, as `MasternodeRegistration` takes; any
    other grant kind is `platform.grant_invalid`. A consent signature (`Masternodes.lock_shared_terms`,
    `approve_shared`) is charged 0: it moves no coin. A funding signature (`sign_shared_funding`) charges the
    wallet's net debit of the shared registration, its reserved inputs less its change, to `Masternode` before it
    signs, outside `TxDraft::prepare` (the registration isn't a `TxDraft`), with `send.grant_exceeded` when the cap
    is short; at the pin that call always refuses (`masternodes.unsupported`, MG-04b D1). Decisions in
    `docs/design/MG-04b-shared-masternodes.md`.
66. **The dissolution's lease (MG-04b §6.3, D18, D80, version 39).** `FlowKind` gains `Dissolution`
    ("Dissolution"): one `MasternodeOp{max_duffs}` grant of the wallet, as `SharedMasternode` takes; any other grant
    kind is `platform.grant_invalid`. `Masternodes.dissolve` and a resend of its operation charge what the wallet's
    share gives up, the penalty and the fee, to `Masternode` before the owner key signs, with `send.grant_exceeded`
    when the cap is short.

**From release 0.1, lane E2** (versions 40 and 41):

67. **The Platform-address move's lease and keys (§2.12).** `FlowKind` gains `PlatformAddressMove` ("Move to Dash
    wallet"): one `PlatformOp{max_duffs: 0, max_credits}` grant of the wallet; any other grant kind is
    `platform.grant_invalid`. Its lease issues no identity, funding or contact-crypto signer, only a signer of dw-vault's
    new `SignerScope::PlatformAddress`: signatures and public keys of the DIP-17 payment-address keys
    `m/9'/coin'/17'/0'/0'/index` (account 0, key class 0, the only ones 0.1 uses) and nothing else (no chain code, no other path), the narrowest scope
    that signs an address-funds input. Each signature first checks that the key derived there hashes to the input's
    P2PKH address. The permit charges `credits`, the quote's, before anything is signed.
68. **The contested lock follows the protocol version (§2.2 Costs, §2.9 `invitation_status`).** The lock of a
    registration with a contested name is the fund to join a contest
    (`fee_version.vote_resolution_fund_fees.contested_document_vote_resolution_fund_required_amount`, 0.2 DASH before
    protocol version 14, 0.1 DASH from it) plus 0.05 DASH: 0.25 DASH, then 0.15 DASH. The quote and the invitation
    check read the network's version with one proven refresh (`protocol.rs`, which keeps the version learned so far
    when the refresh fails, so a failure errs on the dearer lock). A contest past 250 contenders asks a larger fund,
    which the plan's credits already carry.
69. **One move at a time, decided by proved nonces (§2.12, versions 41–43).** `move_to_core` writes the move, with
    each input's address, the nonce it signs (proved + 1) and its proved balance, to the wallet's local settings
    durably and reads it back before the library signs; a write or read-back failure ends the flow with nothing
    signed. Drive takes an address input only at its stored nonce + 1, so of transitions signing one input at one
    nonce at most one executes. A move is `done` only when a proved read shows every input at or past its signed
    nonce (the library's `Ok` is a snapshot of the addresses, not proof of execution: rs-sdk `broadcast.rs:70-77`).
    It is `failed` at once only when it can never execute (not every input was signed). A node's error to a
    signed move, a structure or signature consensus error too, settles nothing: it is one node's answer, not proof
    (#471). Otherwise it is `failed` only when a proof at a height above the first read after its call shows every nonce still below the
    signed one. No timer fails a move: an unknown one stays `pending` and refuses the next
    (`credits.move_pending{id}`, `CreditsError::MovePending`). A move `failed` by height may still execute while
    its nonces are unused, so it keeps holding them: the next move is planned on its inputs alone and must sign
    them at the same nonces, or is refused the same way.
    **Restarts (version 43).** The record is stored able to execute before anything is signed, and only a
    definitive refusal clears that; every `pending` record read back is treated so, one stored by an earlier
    build included. A move whose process stopped after its record (before or after signing, after the
    broadcast, before its outcome was stored), or whose outcome write failed, is settled by the next reads as a
    live one: the first records its height, the nonces reached make it `done`, a higher proof of them unused makes
    it `failed` and holding.
    **Groups (version 43).** When a group's nonces are taken, one proof settles all of it. With equal terms (each
    input's amount, the fee estimate, the payout and the address) the history is the same whichever executed: the
    newest member the library answered is `done`, else the oldest, the others `failed` for good. With other terms
    no evidence says which executed: the newest member is `done` for the group, its `credits` the inputs' proved
    debit since its plan, its payout and fee unattributed (`expected_duffs` and `fee_credits` `None`, its `to`
    `None` unless every member named the same address, in its activity row and, since version 44, in the
    `move_to_core` outcome), and the others `replaced` (`PlatformActivityState::
    Replaced`), not moves the user lost. Move ids carry the proof height and the move count. The activity's rows,
    the moves it settles and its baseline (with the proof height) are one durable transaction. 0.1 assumes one
    device per wallet.
70. **The move's reads pass rule 5 through the trust tally, not the money gate's subjects (§2.12).** The money
    gate re-checks held content of a payee or identity (`money_gate.rs:130-135`; `reverify.rs:94`, `:275`), which
    a Platform-address read has none of. The move's deciding read is instead run inside `trust::scoped`, which
    counts the quorum-key lookups its proofs made (`trust.rs:545`, `Tally::verified`); under rule 5 enforcing with
    the fallback latch set it is repeated within the gate's wait until every lookup was SPV-verified, else
    `platform.context_unavailable` (`Refusal::Unverified`) before anything is redeemed. `platform_activity` takes
    one read and, unverified, decides nothing. The mode and the latch are read **after** each read completes
    (version 43): a read may be what sets the latch (an enforcing mode allows the fallback before the masternode
    list syncs, `trust.rs:393-405`, and serving through it sets the latch, `trust.rs:482-500`,
    `provenance.rs:154`), so that read too is held to the rule before its result is used. This applies to the
    quote, the move and `platform_activity` alike.
71. **An asset lock spends at most 50 coins (version 43).** Every route that funds an asset lock (registration and
    top-up, through `PwLib::fund_lock`; the test-only `platform-addr fund`) bounds it at 50 inputs; the pinned
    builder's own bound is 500 (key-wallet `transaction_builder.rs:29`), and no Platform rule is assumed. Before
    anything is selected or signed, the fewest of the wallet's coins, largest first, that reach the lock is
    counted (no selection takes fewer); past 50 the funding is refused with nothing redeemed or signed. The
    lock's signer then refuses a selection past the bound when the builder shows it, before any input is signed
    (`Signer::approve_inputs`, key-wallet `transaction_builder.rs:827`; version 62), and the builder releases its
    reservation; nothing is signed and nothing reaches the wire. Behind that it signs at most 50 distinct
    sighashes, so a selection past the bound it was not shown fails at its next signature, before the
    transaction is complete. Either refusal is `invalid_argument` (no code
    names an input bound on these routes), its detail asking to consolidate the coins first; the top-up screen
    shows that detail. A refusal at the signer (version 44) ends the funding step not sent: the transaction was
    never complete, so the journal records it `NotSent` (unless an earlier marker of the step leaves it unknown)
    and a retry with fewer coins needs no Repair.

**From release 0.1, lane E1** (version 45):

72. **Shielded funds (0.1 E1, version 45).** §2.13 adds the shielded calls on `DashPay`, their records,
    `ShieldedError` and `PlatformChange::Shielded`. `FlowKind` gains `Shield` (Core → Shielded: one
    `PlatformOp{max_duffs}` grant, the asset lock's funding signer exactly as a top-up's, with the vault's
    `PlatformFunding` scope widened to the shielded top-up credit keys `m/9'/coin'/5'/5'/index`) and `ShieldedSpend`
    (a shielded send or an unshield: one `PlatformOp{max_credits}` grant, charged the quote's total before the
    spend key is derived). A `ShieldedSpend` lease issues the vault's new `ShieldedSpend` key scope instead of an
    identity signer: the ZIP-32 Orchard spending authority of the wallet's account 0, derived inside the vault from
    the seed and handed to the library's free spend functions for one call, never the seed or any secp256k1 key.
    Like the identity-scan key (`ScanKey`), that key leaves the vault once issued (platform-wallet's spend functions
    take the `OrchardKeySet` by reference), so the engine checks the grant's cap before deriving it. The viewing key
    needs no grant: the vault derives it for the session's bind while unlocked or unencrypted, as the DashPay crypto
    signer works, and the engine persists it through the session's store (platform-wallet's shielded changeset) so a
    restart binds without the vault. A spend whose broadcast the library could not confirm is `pending` until the scan
    resolves it, and the facade offers no resend (E0-04 Q15, ruling (c) for 0.1; §2.13 "Unconfirmed spends"). Shield
    locks spend at most 50 coins, and one whose consumption is unknown pends ("Checking") until Platform proves an apply
    or, where that says enough, its use (§2.13 "Shield locks"), blocking no new shield. Its "Check again" reuses the identical outpoint with any proof platform-wallet derives for it, never
    a new lock, new funding or other coins (DEC-1051, widening DEC-1045 (b); the proof paths in §2.13 "Shield locks").
73. **Unrecorded shielded spends (DEC-1057, version 47).** A spend of unknown result whose record platform-wallet could
    not write is marked by the engine in `dispatch.sqlite` (schema 10) before the call returns, or the call is
    `platform.broadcast_unknown`. The marker refuses Close Wallet and the network close or switch
    (`shielded_spend_unresolved`), shows in `ShieldedStatus.unrecorded_spends` (`UnrecordedSpend`), and gates every
    send and unshield of the wallet behind `confirm_unrecorded` (`shielded.unrecorded_spend`); it clears only when a
    proved scan reports all its nullifiers spent (§2.13 "Unrecorded spends"); the user's removal is refused meanwhile.
74. **Shielded still syncing (DEC-1058 #4, version 48).** `shielded.not_synced` carries `reason` (`ShieldedSyncWait`:
    `account`, `tree`, `journal`, `core`, `startup`; `account` for now also covers a first bind a locked, mixing-only
    or watch-only vault cannot serve, which needs the user and gets its own refusal in 0.1.x), and the refusals that wait for something still syncing use it
    instead of a Platform code: the dispatch journal not read (was `platform.unavailable` for shields, sends and
    unshields; only a closing session's) and a shield's funding held for a running SPV or a running DashPay bring-up
    (was `platform.context_unavailable` / `platform.unavailable`). §2.13 "Still syncing".
75. **Platform receive and sends to Platform addresses (0.2 X1b slice 1, version 55).** §2.12 adds
    `platform_receive_address`, `platform_send_quote` and `platform_send`; `PlatformActivityKind::Send`;
    `credits.recipient_invalid{reason}` and `credits.send_out_of_range{min}`. The receive address ships only with the
    send, so what arrives there can be spent from Platform (RELEASE-PLAN §1's reason for none in 0.1). A send reuses
    the move's record (a `kind`, `transfer`, and `fee_from_output`; a 0.1 record reads as a move to Core), its hold
    and its settlement, under the same `PlatformAddressMove` flow and DIP-17 signer; while a send may still land only
    its exact retry, re-signed on its own terms, may follow, so a wallet is never held by a send it cannot repeat. The
    fee's input keeps three
    times dpp's estimate (platform-wallet's band, platform#3040); Max lets the output pay the fee so no remainder is
    left. `dash:` URIs and deep links stay Core-only: the pinned sources define no URI form for a Platform address,
    so its QR code is the bare address and Pay takes a pasted or scanned one. (The band and the grant were revised
    in item 76.)
76. **Sends: one operation, a protocol fee bound, fresh consent (0.2 review round 2, version 55).** The quote returns
    `operation` and `retry_of` and takes `retry_of` (the send a "Retry this payment" retries), and
    `platform_send(operation, grant)` replaces `platform_send(to, amount, grant)`:
    the engine keeps each quoted recipient and amount and sends it once, and a retry of a held send answers that
    send's settled outcome when it landed (§2.12). `max_fee_credits` is the remainder the fee's input keeps (the
    pin's `DeductFromInput` takes `min(fee, remaining balance)`), chosen as small as the band allows, and `None` for
    Max; `credits` and the grant are the amount plus it. `FlowKind::PlatformAddressSend`: a send redeems a fresh
    grant into a one-send lease and refuses a lease id. `PlatformActivity` and `PlatformSendOutcome` gain `may_land`
    and `estimated` (the outcome also `amount_credits` and `fee_from_amount`); identical sends that lost a group are
    `Replaced`. The move record keeps the protocol version it was signed at (`None` for older records). Since #471 no
    node's refusal of an identical retry releases a held send; only proof of its nonces does. The own-address check is
    the payment account's derived pool.

77. **Sends: unique operations, bound grants (0.2 review round 3, version 55).** Operation ids are 128 random
    bits kept in the session's state, so no id of an earlier session or process names a quote. `platform_send_grant`
    and `platform_send_bind` (dw-app `authorize_platform_send`) issue a send's grant for its operation, and
    `platform_send` refuses any other grant for it, unused; a rebind returns the grant it replaced, which dw-app
    revokes. `max_fee_credits` is now `fee_source_credits`, with
    `fee_source`: what the fee source keeps at the quote, not a ceiling (the review round 3 ruling); the outcome's debit is
    the balances' figure, "about".
78. **Sends: the fee source as reviewed (0.2 review round 4, version 55).** A quoted operation keeps its plan; a new
    send whose plan at signing takes the fee from another address, or another amount from the quoted one, is
    `credits.quote_changed` before anything is redeemed, and the host quotes it again.
79. **"Add from Dash wallet" (0.2 X1b slice 1, version 56).** §2.12 adds `platform_fund_quote`, `platform_fund`,
    `pending_platform_funds` and `resume_platform_fund`; `PlatformActivityKind::FromCore`; `credits.fund_pending{txid}`
    and `credits.too_many_inputs{inputs, max}`; `FlowKind::PlatformAddressFund`, whose lease (a `PlatformOp` grant)
    issues the funding signer only: no identity key, no crypto and no credits budget.
    - **The vault.** `PlatformFunding` scope admits the address top-up credit keys `m/9'/coin'/5'/4'/i` beside the
      registration, top-up and shielded ones (dw-vault `paths.rs`; its own commit and key-safety review). The wallet
      holds the `4'` and `5'` account xpubs, so no scope exports these keys: `Full` refuses `Export` at every
      asset-lock credit key too, and at their account nodes (`m/9'/coin'/5'/{1',2',3',4',5'}` and an identity's
      top-up account `2'/i'`), whose private key derives every key below (`SignerScope::allows`).
    - **The flow** is a shield's (§2.13): lock under the journal step `paddr/<k>/funding`, held at most once, then
      `fund_from_asset_lock(FromExistingAssetLock)` of that outpoint. Platform executes at most one apply of an
      outpoint: rs-drive-abci validates the proof in `transform_into_action` (`address_funding_from_asset_lock`
      v0 `mod.rs:73-81`), `verify_is_not_spent` refuses a consumed outpoint (`v0/mod.rs:37`) and an executed apply
      records it used (rs-drive `address_funding_from_asset_lock_transition.rs:39`), so a resume never pays twice.
      Repair accepts `paddr/` steps as it accepts the other funding steps, and `stuck_shield_fundings` lists them.
    - **The minimum** is the fee estimate plus one duff (the shield's rule), not the library's floor of the fee
      rounded up, so the address always gains something.
    - **Attribution.** The fund's record (`platform_address/fund/<txid>`, with its lock's output) is its `FromCore`
      row. During the apply its address is not compared; the hold is taken under the activity read's lock, so a
      read either ran wholly before it or sees it. The record is *armed* durably just before an apply of its lock
      asks for the lock key's signature (made then for a restored lock; a closed one pending again), and the
      arming that apply wrote is undone if it released none; an earlier apply's arming stays. While the fund is
      `Pending` and armed, a rise of its address up to the lock's credits is the fund's (recorded as read); after a
      proved apply the first rise read there is the fund's up to its credits less that. Only a rise beyond them is
      `Incoming`. A fund waiting for its proof, refused before its signature or never tried absorbs nothing, with one
      exception: the arming is written just before the first lock-key signature, so a process that stops in that
      window (or an undo write that fails) leaves a fund armed that released none. Such a fund can take an incoming
      payment to its address, up to the lock's credits, as its own; no coin moves and the totals stay right. The
      credits shown are the proved gain, at most the lock's credits, so a payment arriving while an armed fund
      pends is misattributed by at most the lock's credits less the gain. Completed with the estimate after a
      smaller rise was read, the rest (Platform's fee above its minimum) comes off the next rise of the address.
    - **Completion.** Evidence is by the fund's exact outpoint (a sibling output of its transaction decides nothing;
      the journal's settled txid counts for a lock alone in it). A process that stops after the library marked the
      lock consumed or after the settled record, or a failed write of the fund's record, leaves no proved gain: the
      next activity read completes a `Pending` fund whose lock is known finished with its estimate, `estimated`,
      never by a second lock or apply. Platform's "already consumed" for the outpoint is kept first (the runner's
      `reported` record of the outpoint, apart from an unknown outcome; it neither proves nor settles the lock,
      SR1); the type-4 kind takes the lock as finished elsewhere (`LockFinish::ReportedUsed`, for every later Finish
      of it too: it leaves the card and the recovery; Finish transfers counts it `already_used`). Then, and again on
      each read until written, the record ends: an armed own fund completes with its estimate; an unarmed one closes
      `Failed`; a restored lock's record is removed, so no row and no allowance come of another install's apply
      (only a proved apply completes a restored lock's record). A record closed or removed gives what it absorbed
      back as an `Incoming` row. An unarmed fund whose lock the library no longer tracks once SPV and the scan
      caught up closes `Failed`: the library drops a lock only when a conflicting transaction swept it
      (platform-wallet `sync/reconstruction.rs:418-419`), when it was built and never sent (`sync/tracking.rs:187`),
      or as consumed. The pinned storage reloads only unconsumed locks (`asset_locks.rs:376-402`,
      `manager/load.rs:184-190`), so after a restart the read asks it for each `Pending` fund's stored status by
      outpoint (`SqlitePersister::asset_lock_status`, `Consumed` rows included): a stored `Consumed` completes the
      fund as the live one does. An armed fund whose lock is gone otherwise stays `Pending` (a removed wallet's
      rows go with it, so a re-imported wallet's lock reads as none); the next Check again or Finish resolves it.
      Platform's answer is unauthenticated: a false one hides a lock not applied yet from this app's
      recovery (its value stays on the lock, applicable by any client holding its key; a known limit of this
      version).
    - **Scope.** The fund lists and resumes only this install's locks (a `paddr/` step signed them; a wallet removed
      and imported here keeps its steps). A restore's on a new install and another app's type-4 locks are the
      recovery's (§2.14: `unfinished_transfers`, `finish_transfer`, Finish transfers), finished through the same
      kind: paid to the receive address, with a `FromCore` row recorded first. Only an open own lock that can
      still be finished blocks a new fund.
    - **Independent kinds.** `unfinished_transfers` reads each kind on its own side and names an unreadable one in
      `unread` (as Finish transfers' `FinishReport.unread`), so a shielded side that can't open (the feature off,
      a broken store) never hides stranded type-4 locks, nor the reverse.
80. **The CoinJoin drain lease (0.2 MIX-SHIELD, version 57).** `FlowKind` gains `ShieldDrain` ("Move mixed coins" to
    Shielded): a lease of it takes one `Spend` grant (no `PlatformOp` grant reaches a CoinJoin coin) and issues only its
    duffs' funding signer, the vault scope `ShieldDrainFunding{max_duffs}` (m1 §scopes: CoinJoin account 0's address keys
    and the shielded top-up credit keys, nothing else); no spend signer, contact crypto, identity key or credits. The
    signer is bound to the lease's life, so it stops when the lease ends, on the vault's key too. Registration refuses
    a drain lease `platform.grant_invalid` before a row exists (start, resume and "Finish transfers"); top-up and
    shield take only a lease of their own flow. `dw-app`'s `FlowKindName` mirrors it as `shieldDrain`.
81. **"Move mixed coins" to Shielded (0.2 MIX-SHIELD, version 58).** `shield_mixed_quote` and `shield_mixed_coins`
    (§2.13 rows, `MixedShieldQuote`): every coin of CoinJoin account 0 in one shield lock under the item-80 lease, the
    coins planned under the coin fence and the drain signer bounded to them (one signature per planned coin, the sum
    within the `Spend` grant), the lock pending and resumed as any shield's. `ShieldedError` gains
    `shielded.mixing_active`, `shielded.nothing_to_move`, `shielded.coins_unconfirmed{coins}` and
    `shielded.move_running`. The drain takes the wallet's claim (m3 `start_mixing`, `move_mixed_coins`) and confirmed
    coins only, as a sweep.
82. **The drain's "coins changed" refusal (version 59).** `ShieldedError` gains `shielded.coins_changed`, the drain
    signer's refusal of a coin outside the plan or past the grant (formerly `invalid_argument`): the host quotes again
    on this code alone.
83. **The drain's build check, the shield's input cap and Repair of a move into Shielded (version 60).** The drain signer admits the
    library's build before its first signature only as planned (§2.13 `shield_mixed_coins`), and refuses a credit
    below the library's drain minimum (`shielded.below_minimum{min}`) before signing. A shield or drain build of more
    than 50 inputs is refused there too (`shielded.too_many_inputs`), not at its 51st signature: nothing is signed, the
    Funding charge is refunded and nothing is left for Repair. A shield or drain funding that
    fails after its signature, and was not definitely refused, is `platform.broadcast_unknown{artifact}` from that first call on. `stuck_shield_fundings`
    (§2.13, `StuckShieldFunding`, `ShieldRepairCost`) lists the steps Repair resolves, each priced.
84. **Repair's listing of moves into Shielded (version 61; round-2 fold-ins F1–F4).** `stuck_shield_fundings` leaves
    out a step whose lock was broadcast and waits for its proof or its apply (F2): `pending_shields` lists that lock,
    after the proof window and after a restart alike. The app's listing carries a refusal as a reason and a retry flag
    only, naming no transaction, coin or address (F1). Its copy follows the step's kind: a shield's Repair sends every
    spendable coin of the main balance back to the wallet, a drain's the move's mixed coins back to the main balance
    (F3); a refusal that cannot clear by itself says so, and that moves into Shielded stay paused while the step is
    open (F4).
85. **A registration's or top-up's lock past 50 coins is refused before its first signature (version 62; 0.1.x
    row 62).** The lock's signer refuses a selection of more than 50 inputs when key-wallet's builder shows it
    (item 71), where it refused at the 51st signature after the first 50 were released. Nothing is released, so
    the call ends `Cancelled` with its Funding charge refunded and keeps no claim on the fence; the step reads
    `NotSent` with no release, Repair lists nothing, and the next funding is not held. The refusal is the same
    `invalid_argument`; its detail now names the selection's count ("this payment would use 51 coins ...")
    where it said "more than 50".

**From MG-13** (version 63):

86. **The evonode credit withdrawal's lease (MG-13 P3, P12, version 63; version 64 binds it to its masternode).**
    `FlowKind` gains `MasternodeWithdraw`: one `MasternodeWithdraw{pro_tx_hash, max_credits, destination}` grant of
    the wallet (grant purpose `GrantPurpose::MasternodeWithdraw`); any other grant kind is `platform.grant_invalid`.
    `pro_tx_hash` (wire order) is the masternode the user acted on: its signer signs that masternode's withdrawal
    only, and the facade refuses a call for another before redeeming it (`masternodes.withdraw_target_mismatch`,
    [`mn-engine.md`](mn-engine.md) §4). `max_credits` caps the
    withdrawal's amount plus Platform's fee reserve; `destination` is `None` for an owner-key withdrawal (Drive pays
    the identity's payout key) and, for a payout key, the approved script (`WithdrawalDestination::of_script`, its
    SHA-256), so a withdrawal to any other script is outside the signer's scope. The grant is single use: it yields
    one `MasternodeWithdrawal` signer that its first signature consumes. Its quick-unlock value is
    ceil(`max_credits` / 1000) duffs. The withdrawal charges its amount plus the fee reserve to `Credits` and takes
    the signer in one step, before the owner or payout key signs; the charge goes back when nothing was signed. The
    calls that use it are the masternodes facade's ([`mn-engine.md`](mn-engine.md) §2.5: `withdraw_credits` and
    `retry_withdrawal`).

**From the hooked wallet library** (version 65):

87. **The shielded dispatch hook (version 65).** Every send and unshield goes through platform-wallet's
    `ShieldedDispatch` hook, which the engine sets at each open of the shielded store: nothing is broadcast before
    the engine checked the spend's notes and wrote its artifact (dispatch journal schema 11), and a pass re-sends
    only what the engine accepted (§2.13 "The dispatch hook"). `ShieldedError` gains `shielded.spend_refused`: the
    spend was refused before anything was sent (by the hook, or for a key set that is not the account's). A new
    `shielded.*` code and no existing one: `platform.unavailable` says "Platform did not answer, retry", and the
    other shielded refusals name a cause the user acts on, while this one says only that nothing left the wallet.
    A first send that fails after the library stored the spend returns `pending`, with `unresolved` naming the
    retained armed transition and `unresolved: null` only when an unresolved disposition alone holds the notes; without
    the hook a spend is `platform.unavailable` and no pass runs. `platform.cancelled` ("cancelled
    before anything was sent") is not reused either: it is the outcome of a lock that won the permit or an approval
    that ended, and hosts group it with the ended-approval codes, while a refusal here is neither.
88. **The quote of a move into Shielded and the input-0 planner (1.0 C1a-1, version 68).** `platform_shield_quote`
    (§2.12) plans with the input-0 planner (C-routes C1-4, §0 "Fee on input 0"): every Platform route whose
    transition takes its fee from input 0 (the shield; the top-up from Platform, C3a) keeps the route's reserve
    unclaimed on the first input in `PlatformAddress` order, never the move planner's largest-first fee input, since a
    largest-first plan under `DeductFromInput(0)` would leave input 0 nothing for the fee and Drive would refuse it
    after the record holds. The planner also takes a minimum claim for input 0 and a minimum total (C3a's dpp bounds)
    and refuses below either, typed. It mirrors platform-wallet's own shield planner (`plan_shield_inputs` and
    `select_inputs` at the pin). `CreditsError` gains the transparent `Shielded(ShieldedError)`
    arm, no new code (§4). The shield itself, its record and `MoveKind::ToShielded` are C1a-2.
89. **The hook during a close, the widened hold and the journal-unavailable refusals (version 69).** The dispatch hook
    refuses from the start of a close and during a drain of the shielded passes, and checks again before it writes an
    artifact; a dispatch past that check completes and the close waits for it. A wallet holds the close also for an
    un-acknowledged `Executed` or `Unresolved` disposition, and for a spend stored under the hook and not sent yet.
    While the dispatch journal is unavailable, removal, every seed import, `import_watch_only` and `restore_backup` are
    refused with `storage` before anything changes (§2.13 "Closing with an unresolved spend").
90. **Contact payments from any balance: the shared rows (C-funding D-C5, C5-0, version 70).** `contact_pay_quote`
    and `contact_pay` (§2.5) take `source` = `shielded` or `platform`; the Core payment stays the `TxDraft`. Each
    source is `platform.feature_off` until its slice (C5a Shielded, C5b Platform). A payout is a row of app.sqlite's
    `dp_contact_payout` (wallet, reference, identity, contact, source, `st_hash`, address, credits, expected duffs,
    note, state `pending`/`sent`/`not_sent`, since), written synced before its source record and before anything is
    signed, its reference assigned first (P2, P6). **One lock per pair across every source:** a `pending` row is the
    pair's lock as a `dp_payment_lock` row is; on disk each refuses the other's write (a partial unique index allows
    one `pending` payout per pair), and in memory `check_payment_lock` and the claim refuse every other payment.
    **Restart (P6):** a `pending` row whose source record exists, or cannot be read, is the lock again and only its
    source's evidence settles it. So is a row this install did not write: the row's write puts a marker beside it in
    the wallet's `local:` scope, which a `.dwbackup` does not carry, as it carries neither source record; a restored
    row stays the lock with its address consumed. A row with the marker and no source record (Platform: no move record with its reference; Shielded:
    no `st_hash`, or one no dispatch artifact names) was never signed: it settles `not_sent`, the lock clears and its
    address goes back to the pair. A pair with a payment under way in this process is left to it. **What clears the
    lock (P7):** only proof that it executed or can never execute; a timeout, a failure code or "not found" never
    does, and `resolve_payment_lock` answers `Unknown` until a source's evidence exists. **The address (P5):** the
    pair's reserved address is shared with the Core path; it goes back to the pair only for a refusal before a
    signature, a structure or signature refusal, or P6's restart case; otherwise it is consumed, also when the payout
    is later proved not sent. **Activity (P10–P12):** `contact_activity` and the frequent strip include payouts from
    their rows; the wallet reports an asset unlock that pays a contact's DIP-15 address (key-wallet checks the DashPay
    external accounts for every asset unlock) but counts it as no payment of its own, so it fills `core_txid` and adds
    no row. `begin_flow` takes the payment's source (P15) and `FlowKind::ContactPayFromBalance` is a plain payout's
    lease, which redeems no grant until a source lands. An older build cannot open an app.sqlite with this migration
    (refinery's `abort_missing`), so it never pays a contact a payout row locks.
91. **The library's spend outcomes, read and acknowledged (version 71).** After each pass and at the shielded store's
    open the engine settles each spend's artifact from the library's disposition, then acknowledges it: `NotExecuted`
    at once, `Executed` once its notes read spent in the journal, an unreadable one by its key once its held notes read
    spent; never an `Unresolved` one. `Unattributable` with a confirmed history row reads done, with no retry and no
    gate relaxed (§2.13 "The dispatch hook").

92. **Core Max for Shielded and Platform (1.0 C2a, version 72; C-routes D-C2).** `shield_quote`, `shield_from_core`,
    `platform_fund_quote` and `platform_fund` take a `FundAmount` (`Duffs{duffs}`, `All` for quotes, or `QuotedAll{coin_set}` for execution); the
    quotes gain `max: Option<CoreMax{inputs, left_duffs, arriving_duffs, coin_set}>`; `CreditsError` gains
    `credits.coins_changed`, `credits.mixing_active` and `credits.move_running`. `All` drains BIP44 account 0 only
    (every final coin: confirmed or InstantSend-locked) into one `DrainAll` lock with the fee out of it, under the
    existing `Shield` or `PlatformAddressFund` lease and `shield/<k>/funding` or `paddr/<k>/funding` step, so the
    pending listings, resumes and Repair treat it as any shield's or fund's lock (a kill after it is signed resumes the
    same outpoint). Locked and held coins stay, by the rule of a typed amount, and the permit locks them for the
    build. It refuses while the account has a final coin that rule refuses or a denomination Dash Core counts as
    mixed (no fallback to an amount), past 50 coins, below the floor, while the wallet mixes or another
    move of its coins runs (it holds the CoinJoin claim through the funding), all before signing. The execute reads the
    account again under the coin fence. Version 113 requires the sorted final outpoint set to match the displayed
    quote's `coin_set`. A mismatch returns `*.coins_changed` before the lease, with the grant unused. The grant's
    funding cap must equal the quoted coins' sum. The vault
    cannot see the debit: the call's drain signer (`DrainPlan` with `instant_locked`) signs only the planned coins, one
    signature each, their sum within the grant, and only a build whose inputs are exactly the planned coins at their
    values, each final, and whose one output is the lock's credit burn within the planned fee; anything else is
    `*.coins_changed`, unsigned. Known limit (r1, accepted for C2a): an InstantSend-locked input can be a received
    payment whose own parents are unconfirmed, so a lock of many can pass Dash Core's default limit of 25 unconfirmed
    ancestors; peers then refuse it until those confirm, and the step waits for its proof or Repair clears it. No value
    is at risk.

93. **Credits to an own Platform address (C-routes D-C6, slice C6a-1, version 73).** `withdraw_to_platform_quote`
    and `withdraw_to_platform` (§2.8), the records `WithdrawToPlatformQuote` and `WithdrawToPlatformOutcome`, under
    the existing `Withdraw` lease and `PlatformOp` grant (no new flow). The transition is built at a nonce the engine
    records, shared with withdrawals, and decided by its own effect once the identity's proved nonce shows that nonce
    used (#994: the recipient's proved credits up by the amount and the identity's down by it; a used nonce alone is
    any write's) and, at a nonce a withdrawal shares, by that withdrawal's document. Pinned drive has Drive's address-balance estimator only under
    its `server` feature, so the metered bound prices one address entry at a stored-byte bound (1,024 bytes).
    `PlatformActivityKind::FromIdentity` and its record (C6a-2) and the withdraw sheet's destination (C6b) follow.
    A failed transfer holds the route for ten minutes (§2.8, `withdraw_to_platform`): a refusal is CheckTx's, which
    reaches the engine as no answer, or one node's unproved answer, and neither proves the transfer can no longer
    execute; unlocking it sooner is C6a-2's design. C6b inherits it (BL-925): after a failed transfer it either shows
    `credits.move_pending`, which a withdrawal or ten minutes release, or waits for C6a-2. The nonces known to be
    used are kept per identity over a restart (#994, `used_nonce.rs`, in the wallet's local settings, in no backup; a
    restore from one keeps them) as Platform keeps them: the newest, and which of the 24 below it are not known to be used.
    They are merged from what Platform proved after the wallet's own writes: an identity's nonce state, or a withdrawal's
    document at the id its nonce gives it. An answer that shows a nonce open which is known to be used is from before. On
    one, no transfer and no change of the keys is signed, and no withdrawal at the nonce of a stored write or a retired
    Disconnect (`platform.unavailable`, the grant unused; a withdrawal or transfer asks three times by itself first); any other
    withdrawal, which its document decides, signs past what is known. An older answer that shows nothing of the kind can't be
    told from a current one: what is signed on it at most shares its nonce with a write this device hasn't seen, and is
    never told as done for what that did, with one exception: an equal withdrawal, of as much to the same address. Its
    document is looked for before a withdrawal is signed, also beside a stored write of the wallet's that is another one,
    and a nonce that has it is used; where that read is as old,
    the withdrawal is told as done for the earlier one's. All wallets of the app that hold the identity share what they know, and each has its own write lock: whether an
    answer is from before is asked again after the stored writes are read. A success alone keeps no nonce as used: where no answer shows it yet, the
    withdrawal's row stays and says that it was told, so that it is neither told again nor taken for a later one's result;
    on an answer that shows its nonce open the next withdrawal signs past it, and a transfer, a change of the keys and
    what would sign at a held nonce wait, for as long as an answer can be from before it (an hour).
    A write DashPay Sign sent for another app is kept once Platform shows its nonce used: read after the person has the
    answer, for ten seconds at most, with the identity's next write waiting meanwhile. The value has a checksum over the network, the
    wallet, the identity, the state and its time. One that can't be read, whose checksum doesn't match, or that
    can't be a state of Platform's, is unknown, not none: every write of the identity is refused until Platform proves its
    nonces at a block five minutes after that was noticed, by the later of the device's clock and the block proved then. The
    library refuses an answer whose block is more than 31 minutes off the device's clock, either way, so what stays is a
    clock 5 to 31 minutes slow. On a test network what is kept falls with the old chain, for every wallet of the app, an hour
    after the last of it was learned; on mainnet never. Another device with the same recovery phrase that
    moves the same amount to the same address at the same time can't be told apart. Before C6b offers Max, T2 measures the fee Platform charges for one
    recipient at a fresh address against the 48.6M-credit reserve.

**From lane C, D-C4** ([`C-funding.md`](../design/C-funding.md), version 74):

94. **Registration from the Shielded balance: the quote and the start's checks (C4b-1; F14, F16, F17).**
    `RegistrationFunding` gains `Shielded{denomination}`, and `RegistrationQuote` gains `readiness:
    Option<ShieldedReadiness>`, set for that funding only. `ShieldedReadiness{denomination, checks, ready_at}`:
    `denomination` is the smallest member of the protocol version's `shielded_identity_create_denominations` (PV12: 0.1,
    0.3, 0.5, 1 DASH; PV13 and PV14: 0.03, 0.1, 0.25, 0.5, 1 DASH; credits) that, less the create's fee for the notes
    the library would select (`compute_shielded_identity_create_fee`, the six registration keys), covers the names and
    the profile; `None` when none does. The fee counted is at least the Core path's create bound, as Platform meters the
    create's fee. `checks` holds every `ShieldedCheckState{check, ready}` in this order, which is the start's:
    `pool_active` (protocol version 12 or later), `feature_on` (Platform runs), `denomination`, `balance` (the notes
    cover it), `no_unsettled_spend` (no unrecorded, unresolved or held spend of the wallet, and the dispatch journal
    read), `synced` (the ledger established and its tree scanned), `rested` (3 hours since the newest time of the
    wallet's unspent own notes and incoming notes: when the engine first saw the note, or a row's earlier non-zero
    `created_at`. The library stamps no time on a row a scan derives, and files a shield from another device of a wallet
    that has spent as a `SelfTransfer` and a payment batched with an own operation under no row of its own, so the
    engine keeps its own clock in the wallet's local scope of `app.sqlite`, per note commitment, recorded at each
    completed sync pass and each quote for every unspent own note, whatever its row, and every incoming row's note;
    change from the user's own spends rests too. A recorded time never moves. A spent note's time is also no later than
    the earliest recorded time of a note after it in the commitment tree, other than a note of a row this device
    recorded: a row a scan derives late is first seen long after its note arrived. The notes first seen in the wallet's first
    completed shielded scan in this install, after it was created, restored or imported, are restored and count as
    rested once `synced`, and so are notes first seen before that scan's mark is recorded; a re-import starts a new
    first scan. Before that scan completes, or when the clock cannot be read, `rested` is not ready and `ready_at` is
    `None`). `ready_at` is when `rested` will hold; a `shielded_not_ready` refusal carries it only when `reason` is
    `rested`. The quote's `grant` is `max_duffs` 0 and `max_credits` the denomination plus the names and the profile;
    `remaining_credits` is the denomination less the fee, the names and the profile. `start_registration` with
    `Shielded` runs every check again before anything is read for the ledger, written or redeemed, with no override:
    `pool_active`, `feature_on` or `denomination` failing is `platform.feature_off{feature: "shielded_registration"}`
    (no member of the version's set can pay, an empty set included); any other is the new
    `registration.shielded_not_ready{reason, ready_at}` (`reason` the first check that fails). Then a `denomination`
    other than the quote's is the new `registration.quote_changed` (C-funding F4). A start that passes both is still
    `platform.feature_off{feature: "shielded_registration"}`: C4b-2 adds the flow step. The stored `funding` kind
    `shielded` (`denomination`, `fallback` the wallet's own Platform receive address, which C4b-2's start reads, and
    `identity` once known; funding version 1) is decoded, and a row of it reads `registration.unsupported` here: never
    funded, advanced or discarded until C4b-2.

**From H-09** (the trust release gate; MG's 1.0 ruling, no surface change):

95. **Rule 5 for contact payments and masternode withdrawals in every mode.** 1.0 ships the degraded mode (DEC-168:
    the masternode list SPV holds is not yet chained to the blockchain, rust-dashcore #1200 is not in the graph), and
    key serving is unchanged. Rule 5 is no longer suspended where Platform data says where money goes or confirms it
    to the user: a contact payment's `prepare` (and "Accept and pay") and a masternode credit withdrawal hold item 55's
    `Enforcing` rule under the degraded default too (`TrustProvider::strict_rule_5`). A contact whose shown data has no
    `dp_trust_verified` record of its current content waits up to 60 s for a re-fetch on SPV-verified quorum keys, then
    is `platform.context_unavailable`; a withdrawal on an unverified identity read is
    `masternodes.withdrawal_destination_checking` (the engine's reason `unverified`, which dw-app does not carry; the
    quote's destinations read `checking{reason: unverified}`).
    A record, once written, is durable and covers only the content it was written for, so a later payment to the same
    contact moves without a fetch, and a replaced request waits again. Top-up, credit transfer and credit withdrawal
    keep item 55's degraded reading (DP3-04 D4: they pay the wallet's own identity or addresses). An address a
    contact payment's broadcast gave back unsent keeps the re-check flag it had (a retry pays it again). The
    trusted-only toggle turns rule 5 off as before, and only in developer builds: a release build ignores a stored
    `trust.trusted_only` and cannot set it. A contact's data that changes while the gate waits is
    `platform.context_unavailable` too. Our own request held without the `autoAcceptProof` Platform has verifies when
    every other field matches, and is recorded under its own kind (`contact_request_sent`); a received request
    must match exactly. A request held under the payee that names another identity refuses the payment in every
    mode, the toggle too. A contact payment needs a record of the contact's current content even where the
    fallback was never used (a wallet store may come from an installation that used it). A session whose wallet
    store holds a wallet app.sqlite never named also shows its Platform data as unverified until re-fetched. A
    withdrawal's recovery takes candidate scripts only from a verified identity read.

96. **The top-up from the Platform addresses (C-routes D-C3, slice C3a, version 75).** `top_up_from_platform_quote`
    and `top_up_from_platform` (§2.8), the records `TopUpFromPlatformQuote` and `TopUpFromPlatformOutcome`,
    `PlatformActivityKind::ToIdentity` (its row's `to` is the identity, base58) and the move record kind `to_identity`.
    A top-up is a move with another target, so it keeps every rule of §2.12's moves: one proved read with rule 5, one
    hold per wallet, the record before signing, nonces at proved + 1, settlement by the inputs' proved nonces. Its
    plan is item 88's input-0 planner with three times dpp's minimum fee as input 0's reserve; the claims total the
    amount. A held top-up admits only an exit of exactly its inputs at its nonces, and the exit's withdrawal document
    decides which of the two executed (C3-9). No new error code.
    On mainnet since its funds review in 1.0 (item 106). **Disclosed limits.** (#732) With the same recovery phrase
    active on another install, that install can sign at the nonce this top-up took; the top-up then reads `Done`
    although the identity was credited nothing, and the next outgoing movement from input 0, up to about its claim and
    fee, can be hidden from `platform_activity`. Balances stay correct (proved reads). (#717) An exit must take every
    held input within the 500 DASH withdrawal cap: when an input address receives funds after the top-up was signed and
    so holds more than that, the held top-up can have no exit until it lands or fails for good.

## 8. Release 0.1: network choice and SPV by default (`dw-app`, not the facade)

These are the desktop app's own commands and launch rules, recorded here for the UI lane; no contract test checks this
section. The choice is kept in `<data root>/network.json` (`dw_engine::network_choice`, shared with `dwcli network`):
`{"network": "mainnet" | "testnet"}`, written atomically; a missing or unreadable file is no choice.

| Command | Semantics | Errors |
|---|---|---|
| `getNetworkChoice()` | `NetworkChoiceView{chosen, saved, active, forcedByFlag, firstRun}`: the saved choice (`mainnet` when none, `saved: false`), the network the window is on (`active`; `launchInfo.network` follows it), whether `--network` or a flag of one network pinned the window (`forcedByFlag`; the saved choice then applies only to a launch without the flag), and whether no network was chosen yet (`firstRun`: no choice saved, not pinned, and no network's data from an earlier build; the renderer then opens no network until Welcome's choice, #1867). | `io` |
| `switchNetwork(network)` | `NetworkSwitch{opened, choice}`. A pinned window saves `mainnet` or `testnet` and stays (`opened: null`). Otherwise it moves the window. It closes the window's network through `Engine::close_network_unless_busy`: the network's operations are paused (new ones wait), and it refuses while a Platform flow (a lease not revoked or ended), mixing or an unreturned broadcast runs, checked at once and again once the operations already admitted have finished (up to 2 s; still running then: `draining`). So a flow, a mixing start or a broadcast admitted before the switch is either refused for or finished before the close, never cut. Then the engine's own refusals. On any refusal the session, its drafts, the window network and the choice stay, and the waiting operations run. Once closed (the vault locks, grants go) it opens the other, SPV as at launch; on a failed open it reopens the network it left and saves nothing. If the target refused as damaged, the error carries its recovery screen. Back boots the page on the original network. Other failed opens carry `rolledBack` and the renderer boots again. On success it sets the window network and title, saves the choice and boots the page again. | `app.network_busy` (`networkBusy{flows, stalled, mixing, broadcast, draining}`; `stalled`: every flow waits for a proof or a grant, which a lock ends), close's `wallet`, `shielded_spend_unresolved` and `app.transfer_preparing` (a transfer waits on its wallet's start-up) (`networkCloseRefused{reason}`), `app.network_switch_failed` (`networkSwitch{network, rolledBack}`), `storage_refused` (damaged target), `invalid_argument` |
| `recoverInFreshFolder(network)` | With `null`, recovers the window’s network. From a failed switch, takes its `mainnet` or `testnet` target. The engine authorizes recovery for that network’s last open, preserves the refused folder, and marks the fresh folder for recovery-phrase setup. An explicit network is saved for the next start after recovery succeeds. If that write fails, retry saves the same network choice using the committed redirect. | `invalid_argument`, storage and I/O errors |

- **Which network opens.** `--network` when given; else the saved choice; else mainnet. Read once, when the data root
  is known (`AppState::new`); a `switchNetwork` moves it afterwards, and the window title follows it. `--network`, or
  any flag of one network (peers, DAPI, quorum URL, CA certificate, protocol version, `--no-platform`, collateral RPC),
  pins the window: a switch only saves the choice.
- **SPV by default.** Opening the launch network starts SPV on mainnet and testnet unless the app was launched with
  `--no-sync`; on regtest and devnets only with `--sync` (they name their peers; the self-test and the E2E jobs open
  regtest without `--sync` and see no change). `--sync` is still accepted everywhere; the last of `--sync` and
  `--no-sync` wins. A failed start leaves the network open, readable offline.
97. **Registration from the Platform addresses: the quote and the start's checks (C4a-1; F2–F5, F9; version 76).**
    `RegistrationFunding` gains `PlatformAddresses{funding_credits, fee_reserve_credits}`, `RegistrationQuote` gains
    `platform: Option<PlatformRegistrationQuote>`, set for that funding only, and `RegistrationError` gains
    `Credits(CreditsError)`, which carries a Platform plan's `credits.move_pending{id}` (a Platform error inside it is
    `Platform`). `PlatformRegistrationQuote{funding_credits, fee_credits, fee_reserve_credits, debit_credits}`: the
    plan reads the payment account's addresses once under rule 5 and is refused with `credits.move_pending` while a
    move of the wallet holds nonces the read shows unused (a registration signs no other record's terms). The identity
    receives `funding_credits`, exactly: what its names and profile take, at least dpp's
    `min_identity_funding_amount`. The inputs follow C-routes C1-4's input-0 planner: input 0 is the first funded
    address in `PlatformAddress` order whose balance is above the reserve, and keeps `fee_reserve_credits` unclaimed;
    later addresses below `min_input_amount` are left out; the claims are `funding_credits` with no change output
    (when a later input's last claim is raised to `min_input_amount`, `funding_credits` is the claims' sum).
    `fee_credits` is dpp's `calculate_min_required_fee` of an identity create from those inputs with the six
    registration keys and no output, shown as "about": Platform meters the fee from input 0.
    `fee_reserve_credits` is three times that fee (the top-up's band) for exactly the inputs the plan takes: a reserve
    sized for another count plans again, and a selection that never settles on its own count is refused
    (`platform.insufficient_credits`). Input 0's claim below `min_input_amount` reports input 0's balance against the
    reserve and that minimum.
    `debit_credits = funding_credits + fee_reserve_credits`, the planned debit, which sizes the grant (not a bound on
    the loss: Platform meters the fee from input 0, which C-funding F5 leaves without a ceiling); the quote's `grant` is
    `max_duffs` 0 and `max_credits` the debit plus the names and the profile; `remaining_credits` is
    `funding_credits` less the names and the profile. No address above the reserve, or too little in all, is
    `platform.insufficient_credits`; on mainnet, after the request's own checks and before any name is looked up or
    the addresses are read, `platform.feature_off{feature:
    "platform_registration"}` (the flag is off there until its funds ruling, on for every test network); Platform off,
    `platform.feature_off{feature: "platform"}`; a protocol version
    without address funds, `platform.feature_off{feature: "platform_addresses"}`. `start_registration` with
    `PlatformAddresses` plans again before anything is read for the ledger, written or redeemed: numbers other than
    the plan's are `registration.quote_changed` (C-funding F4); the plan's are still
    `platform.feature_off{feature: "platform_registration"}`: C4a-2 adds the flow step. The stored `funding` kind
    `platform_addresses` (`funding_credits`, `fee_reserve_credits`, and, written together by the funding step, `inputs`
    with each address, the nonce it signs at and its claim, and `identity`, the id those inputs and nonces give;
    funding version 1) is decoded, and a row of it reads `registration.unsupported` here: never funded, advanced or
    discarded until C4a-2.

98. **A contact paid from the Platform balance (C-funding D-C5, C5b, version 77).** `contact_pay_quote` and
    `contact_pay` with `source: platform` (§2.5). **Off on mainnet:** there the quote, the payment and
    `begin_flow(ContactPayFromBalance, platform)` keep the refusal every network gave before,
    `platform.feature_off{feature: "platform_contact_payment"}`; testnet, devnet and regtest pay. The payout is a new internal move kind, `ToContact`, beside
    `ToCore` and `Transfer` (§2.12): an address credit withdrawal whose Core script comes only from the pair's address
    reservation inside the same call (P4); `move_to_core` keeps refusing any address that is not the wallet's own.
    **Order (P2):** the payee, the pair's lock and rule 5 on the payee; the wallet's coin fence; then under the move
    lock the proved read, `credits.move_pending` beside any record that holds, the withdrawal range and the plan
    (its fee source keeps three fee estimates, P8); the grant's cap; the lease (`ContactPayFromBalance` from a
    `PlatformOp` grant, or that flow's lease, which ends once its payout claims an address); the reservation and
    rule 5's re-check; the claim; the payout row (reference = the move's id, `st_hash` = the withdrawal's document
    id) synced; the move record; only then the signature. A call error after a signature settles nothing: a
    consensus refusal may be a node's answer, so the payout holds and its address is consumed. **Settlement (P7,
    P8):** a `ToContact` group with any signed nonce taken settles on each withdrawal's document, read by id (from
    the first input's nonce and address and that withdrawal's script) verified as a contact
    payment's payee is (an absence needs the nonce read verified too): the payout's document present,
    it is `done` and its row `sent`; absent at a height at or above the nonce proof, the member whose document is
    present is `done`, or with none present every member `failed`, and the row `not_sent`, its address consumed. A
    present document is final (the withdrawals contract owns it); an absence below the nonce proof settles
    nothing. Main's rule for groups with other terms never applies to such a
    group. **Beside a held payout (C-routes §0):** nothing while it is `pending`; once `failed` by height, a
    "Move to Dash wallet" at its exact inputs and nonces may run (its way out when its fee input fell short); every
    other new move, send, shield and payout is `credits.move_pending`, and the contact stays locked. Its own re-sign
    is not offered in this version. The exact-terms set stays `Transfer` alone. **Restart:** a row whose move
    record settled meanwhile settles at the load; one whose record still holds is the lock again. A row restored
    without its record settles `sent` once its document (`st_hash`) is proved; until then it is the lock. **Activity
    (P10):** `PlatformActivityKind::ContactPayment` rows, with `PlatformActivity.contact` from the payout row.
    `ContactError` gains `Credits` for the move's own refusals (`credits.move_pending`,
    `credits.withdrawal_out_of_range`).

99. **Shielded → Platform (C-routes D-C1, slice C1b-1, version 78).** `unshield_to_platform_quote` and `unshield_to_platform` (§2.13): on every network (until its funds review in 1.0 a mainnet flag, `unshield_to_platform`, refused both first, before the wallet or its shielded store was opened; the review removed it); an unshield from the wallet's notes to one of its own Platform addresses (C1-1: the Platform payment account; its receive address by default), through platform-wallet's keyset entry point under the dispatch hook, with `unshield_to_core`'s gates and outcomes. A foreign `to` is refused before the grant. Attribution of the address's rise (`FromShielded`) is a later slice; until then the rise reads as an `incoming` row.

100. **Credits from Shielded, attributed (C-routes D-C1, slice C1b-2, version 79).** `PlatformActivityKind::FromShielded` and its record in app.sqlite (`platform_address/from_shielded/<activity>`: the spend's activity and transition hash, the source (tagged; `unshield` now, room for a registration's refund later), the address, the credits, the state, `armed` and when, each part of a rise it absorbed and when it was read, what it has still to read, what its first read did not show, and the baseline height it was settled done at). The dispatch hook, in its accept of an unshield, checks the signed transition against the address and credits the engine quoted, writes the record unarmed before the artifact and arms it after, under the Platform move lock taken after the shielded wallet lock; its admission of a re-send arms a record a stop left unarmed first, so no unshield leaves without an armed record (one dispatched before records were kept has none and reads as `Incoming`, as before). The signed transition's total must equal the quoted total (credits plus fee). The activity reads settle it by the spend's artifact (executed by the library's own proof, or by the release of a refused first send (#444) that published a padding nullifier: `Done`, rule 2, a confirmed but unattributable spend stays `Pending`; not executed: `Failed`, each part of its absorbed rise taken over by the address's other records armed before that part was read, and the rest given back as `Incoming`); a done record's rise still to read takes from what the first read above its settled height that compares its address finds `Incoming` there, the oldest record's first, and what that read does not show is never taken from a later rise, only from a give-back. A fund's give-back (a closed fund, a removed restored one) offers each absorbed part to the address's records armed before it first; fund records keep their parts only when the address has a `FromShielded` record, so other funds are written as before (`changes` is unchanged). `unshield_to_platform` returns `UnshieldToPlatformOutcome` with the record's row id.

101. **Paying a contact from the Shielded balance (C-funding D-C5, C5a, version 82).** `contact_pay_quote` and
    `contact_pay` take `source: shielded`: an unshield to the contact's reserved DIP-15 address, which no host input
    names (P4). Its gates are the unshield's (P3): the dispatch hook, the wallet's shielded lock, `confirm_unrecorded`,
    the quote again under the pass hold, Platform's withdrawal range; the pair's lock is read again under the shielded
    lock, and every refusal before the reservation takes no address, every one before the lease keeps the grant. The
    lease is `ContactPayFromBalance` from a `PlatformOp` grant (or a `begin_flow(ContactPayFromBalance, shielded)`
    lease, which pays one payout: it ends once that one may have been sent, so a repeated call with it is refused
    before an address, `platform.lease_expired`): the shielded spend key and the contact crypto, no identity key, no funding or Core spend
    signer; a grant capping no credits is refused before it is redeemed; a `ContactPayment` lease is refused before an
    address is taken (`platform.grant_exceeded`: it caps no credits).
    `begin_flow(AcceptAndPay, shielded)` stays `platform.feature_off`. The payout's reference is `sh-` and 32 hex digits. **The hook (P6):** with a payout
    armed under the wallet's shielded lock, the hook accepts only a withdrawal to Core, and only once it has written
    the spend's `st_hash` into the payout's row, synced; that write runs before the artifact's, and any failure
    refuses the spend, so the library sends nothing. Once the artifact is written the hook records, synced in the
    payout database, that the library may send it; a failure there settles the artifact `not_executed` and refuses
    the spend. **Outcomes (P5, P7):** a `Done` spend is sent; a spend whose
    transition never reached the journal (no `st_hash`, or an `st_hash` with no artifact and no recorded dispatch) is not sent, the lock clears
    and the address goes back to the pair; a spend the hook refused after its artifact (settled `not_executed`) is
    not sent with the address consumed; a pending spend and any other failure once the artifact exists hold the
    contact with the address consumed, the last as `platform.broadcast_unknown{artifact: reference}`. A pool-floor
    refusal is a failed broadcast whose notes the library holds (`Unresolved(Cancelled)`): `pending`, and it stays
    held until A5 reads it definitely unsent (C-funding open item 6). From its row on the payout is the pair's lock,
    shown by `payment_lock` while its call runs; `resolve_payment_lock` and a pass leave it to that call. **Settlement (P9):** the artifact alone settles a held
    payout: `executed` with the library's own `executed` disposition, or settled `executed` by the release of a refused
    first send (#444) that published a padding nullifier, is sent, `not_executed` is not sent with the
    address consumed; anything else keeps the lock: the user's acknowledgement in Repair, an execution the library
    could not attribute (shown as executed once its history row is confirmed), and a recorded dispatch whose artifact
    the journal lacks (a lost or older dispatch.sqlite). A kill after the artifact and before the dispatch record,
    followed by the loss of dispatch.sqlite, reads as never sent: that double fault is not covered. Each pass's tail, `resolve_payment_lock` and a load settle it
    the same way. **History (P10):** `ShieldedActivity.contact` names the contact a withdrawal paid, from the payout
    row whose `st_hash` the row's artifact carries, else by the destination address through the payee scripts with
    their shared-xpub exclusion; a withdrawal rebuilt from the seed alone carries no destination at the pinned library
    and stays unnamed. `ContactError` gains `Shielded(ShieldedError)` with the pool's codes. The same payout,
    lease and attribution rules apply on mainnet and testnet. The Shielded spend build gate (item 111) still
    applies; `AcceptAndPay` remains Core-only.

102. **A top-up from Platform as its Confirm showed (C-routes D-C3 review, version 81).** `top_up_from_platform`
    takes `fee_input: Option<PlatformAddressRow>`, its quote's input 0 (the fee source): a plan at submit that takes
    its fee another way (another address, or the same one with another claim) is `credits.quote_changed` before the
    grant is used, nothing signed. A plan that differs only by the input count's reserve is re-planned at each
    larger count, and the one that takes the fee as quoted signs (a Max confirms its own quote). `None` plans as
    before. `PlatformAddressBalance` gains `sends_active` (`#[serde(default)]`): false below
    `ADDRESS_FUNDS_INITIAL_PROTOCOL_VERSION`, where a send or a top-up is `platform.feature_off`.

103. **The exit of a held top-up from Platform (C-routes D-C3, C3-9, version 84).** `MoveToCoreQuote.exit_of`
    and `move_to_core`'s `exit_of` (§2.12). The quote names the held top-up from Platform it was planned beside,
    on that top-up's inputs only; the move passes it. With it, the move is `credits.quote_changed` before the grant
    is redeemed, nothing recorded or signed, when that top-up no longer holds (it landed, settled or never held,
    looked up before the read-behind check, so a read behind the landed top-up answers changed too), when its
    inputs no longer carry the amount, or when the planned inputs and nonces are not that top-up's. Without it, a
    move beside a held top-up is refused as beside any hold. The host passes an exit the quote's planned
    withdrawal, never `All`. A failed exit can keep its credits (another device took the nonce first); the host
    says so and points at the Platform balance, with no engine flag.

104. **Registration from the Platform addresses: the funding step (C4a-2; F5–F10, F22; version 85).**
    `start_registration` with `PlatformAddresses` whose numbers are the plan's now writes the row (on mainnet it is
    still `platform.feature_off{feature: "platform_registration"}` before anything is read, written or redeemed, and
    the flow step refuses there too). The grant must carry no duffs (`platform.grant_invalid`, as a claim's); a
    vault grant is redeemed into a `Registration` lease that also carries the Platform-address signer, and a lease
    named as the grant that does not carry it is `platform.grant_invalid`. A contact payout's lease (`ContactPayFromBalance`)
    named as the grant is `platform.grant_invalid` before that check, nothing redeemed. A row of the `platform_addresses` kind is
    run: at `KeysPrepared` the step takes the move lock, reads the addresses once under rule 5, settles the wallet's
    moves, and with no plan stored refuses while any move is pending or holds (`credits.move_pending`, a wait),
    plans again (numbers other than the stored ones fail the row `registration.quote_changed`, not retryable,
    nothing written), writes the plan (`inputs`, `identity`) into the row's `funding`, then a move record of kind
    `register` naming the draft, `pending` and able to land, read back, and only then signs the identity create from
    addresses at the plan's nonces (Platform's + 1) with the registration keys of the row's index, input 0 paying
    the fee (`put_with_address_funding`). The permit charges `funding_credits + fee_reserve_credits` to the lease's
    Credits budget. A row with a plan settles by evidence alone, with no lease: the SDK's proved result, or every
    input at or past its signed nonce with the planned identity proved present at or above that read's height, is
    `IdentityRegistered` with that identity; the plan's nonces all unused with its record pending is `waiting:
    payment_unknown` (new `RegistrationWait::PaymentUnknown`; the run reads again on its own); failed by height and
    able to land is `waiting: payment_held` (new `RegistrationWait::PaymentHeld`): a "Move to Dash wallet" at the
    record's inputs and nonces may run beside it, and a resume signs the same plan once more (once per run); the
    exit's withdrawal document present clears the plan and fails the row `registration.quote_changed`, not retryable
    (back to Confirm); the nonces taken with the identity proved absent and no exit executed adopts an identity of
    the seed at the row's index, else fails the row with the new `registration.refunded`, not retryable, plan
    cleared (Platform took a penalty; what is left stays on the addresses); a create of a plan this pass made that
    released no signature in the process that made the call, or whose inputs' nonces another transition took in
    part, clears the plan and the row plans again (a refusal that released nothing takes its own step: a park for
    authority, a network wait or a retryable failure). A failed or behind identity read decides nothing. A re-sign
    of a held create that releases no signature or is refused by the structure check leaves that create held and the
    row parked on it. Nonces taken by a create that no record of this draft able to land made plan again when
    another draft's record names the same identity; otherwise the identity proved present is adopted only as the
    seed's identity at the row's index (else the row plans again), and the identity proved absent fails the row
    `registration.refunded`, since a restored plan may have been signed by another install. A create refused after a
    signature left (the structure check included) keeps its hold, as does a stored plan this install holds no record
    of that releases no signature. A row with no plan whose index already holds an identity of the seed takes it
    (`IdentityRegistered`) before anything is planned. On mainnet `resume_registration` of a Platform-funded row is
    `platform.feature_off` before any grant is redeemed, Finish transfers skips it, and no step past `KeysPrepared`
    runs. A read behind a done `register` record refuses the plans of sends and withdrawals too. A stored plan that
    repeats an address, claims nothing at an input, names nonce 0 or claims other than its stored funding is refused
    (`internal`) before anything is recorded or signed. While a plan is stored and no identity is adopted,
    `funds_committed` is true and
    `discard_registration` is refused. A parked row's status reads `payment_held` from its stored record, else
    `payment_unknown`. The `register` record shows in `platform_activity` as `to_identity`. The registration planner
    (quote, start and step alike) leaves out any address at the last nonce (`u32::MAX`), and before refusing
    `platform.insufficient_credits` it tries every input count up to dpp's maximum and every input 0, fewest inputs
    first, each with the reserve for exactly that count. A held `register` record has the way out item 103 gives
    a held top-up: `exit_of` may name it, on its inputs only, and the two settle by F10's evidence.

105. **Continue on a Platform-funded registration (#685; F5, F22; version 86).** `RegistrationStatus` gains
    `from_platform`, true for a row whose stored funding is `platform_addresses`, read from the row alone.
    `registration_resume_grant` sizes such a row's grant as it sizes a claim's, from the row alone and never from a
    quote (a quote of the addresses refuses `credits.move_pending` while the row's create holds them): no duffs, and
    while the identity is not created its stored `funding_credits` plus `fee_reserve_credits`, then the names'
    credits and a pending profile's, with no other headroom. A row whose stored funding misses a field, whose plan
    is half stored, or whose plan is not one the funding step makes (an address twice, nonce 0, a zero claim, the
    claims other than the stored funding, an address or an identity that does not parse) is `invalid_argument`, sized
    from no default. On mainnet it is
    `platform.feature_off`, sized not at all. `resume_registration` is unchanged: on mainnet it is
    `platform.feature_off` before the grant is redeemed, a grant with duffs is
    `platform.grant_invalid`, and a held row signs only its stored plan, once more. A grant is not bound to the
    row it was sized for: like every `PlatformOp` grant it caps what any one redemption may take, which the user
    approves.

106. **Platform address funds off on mainnet (version 87).** The Platform addresses' own funds paths have a mainnet
    flag, `platform_address_sends`, off in this build whatever Platform's protocol version (a later release turns it
    on after a mainnet canary; a const beside the top-up's flag, not a setting). On mainnet each refuses
    `platform.feature_off{feature: "platform_address_sends"}` as its first step, before any network read, grant,
    write, signature or broadcast (reading the local move store first is allowed): `move_to_core_quote` and
    `move_to_core`, `platform_send_quote` and `platform_send`, `platform_receive_address`, `platform_fund_quote` and
    `platform_fund`, `withdraw_to_platform_quote` and `withdraw_to_platform`, and `platform_shield_quote`; any later
    action that shields from the Platform addresses carries the same flag. Only these pass on mainnet: a move while a
    stored move, contact payment or top-up may still execute, at that record's very inputs and nonces and only to one
    of the wallet's own Core addresses (a held send still answers `credits.move_pending`); a send whose `retry_of`
    names a stored send that still holds, on its exact terms (any other recipient or amount, or a settled record,
    answers the flag, never `quote_changed` or the settled outcome); a fund lock's resume and the recovery's Finish;
    and `platform_activity` and `sync_platform_addresses`, which sign nothing else. A hold that the call's own read
    settles leaves the flag's refusal, with nothing planned, granted or signed. `platform_send_grant` and
    `next_receive_address` stay as before (a grant with no quote is `invalid_argument`). Reads of the balance stay.
    The top-up from Platform, Platform-source contact payments, `unshield_to_platform` and a registration from the
    addresses keep their own mainnet flags (the top-up's and `unshield_to_platform`'s are gone in 1.0, below). On mainnet a move's destination that is not one of the wallet's own Core
    addresses (`invalid_argument`) answers the flag, and so does a move with `exit_of` (item 103) whose top-up no
    longer holds, whose plan is not at that top-up's inputs and nonces, or beside which another record holds;
    inputs that no longer carry its amount stay `credits.quote_changed`, and the move's other errors keep their
    codes. `PlatformAddressBalance` gains `sends_off` (`#[serde(default)]`): the
    flag's feature where it holds the paths off, `sends_active` then `false`. Testnet, devnet and regtest are
    unchanged.

    Since #1873 the flag is on for mainnet (`ADDRESS_SENDS_ON_MAINNET`): `move_to_core_quote`, `move_to_core`,
    `platform_send_quote`, `platform_send`, `platform_cancel_quote`, `platform_cancel` and `platform_receive_address`
    run on mainnet as on every other network, and `sends_off` is `None`. Below the address-funds protocol version
    the receive address and the sends are refused on every network (`platform.feature_off{feature:
    "platform_addresses"}`); `move_to_core_quote` and `move_to_core` now check that version too, after the flag and
    before any read, grant or write. The other
    paths of the list above keep a mainnet flag of their own, checked first: `platform_fund_quote` and
    `platform_fund` (`platform_address_fund`), `withdraw_to_platform_quote` and `withdraw_to_platform`
    (`identity_to_platform_addresses`, until #3443) and `platform_shield_quote` (`platform_shield`).

    In 1.0, after their funds review, "Add from Dash wallet" (`platform_fund_quote`, `platform_fund`), the top-up
    from Platform (`top_up_from_platform_quote`, `top_up_from_platform`, item 96) and Shielded → Platform
    (`unshield_to_platform_quote`, `unshield_to_platform`, item 99) run on mainnet as on every other network: their
    own flags (`platform_address_fund`, `top_up_from_platform`, `unshield_to_platform`) are gone. The fund and the
    top-up answer `platform_address_sends` first where a build keeps it off. Below the address-funds protocol version
    the fund and the top-up are refused on every network (`platform.feature_off{feature: "platform_addresses"}`), and
    Shielded → Platform below the pool's (`shielded.not_active`). `withdraw_to_platform_quote` and
    `withdraw_to_platform` keep `identity_to_platform_addresses` (until #3443).

107. **A group settled with no named winner, and a held move's quote (version 87).** A move record gains
    `unattributed` (`#[serde(default)]`, persisted): set by the activity read's settlement on every member of a group
    of moves that share inputs and nonces with other terms (the newest, `Done`
    with the group's proved debit, included; the others `Replaced`), and on every present exit of a top-up's group
    settled when no withdrawal document names the winner (the newest `Done`, the others `Failed`). Exits paying one
    address share one withdrawal document, so a document read present for one of them is present for each, read or
    not: two such exits of other amounts are that unattributed case, never a winner by whichever was read. A group of equal
    terms, or one whose winner a document names, is not marked: its `Replaced` rows stay "replaced by a retry".
    `PlatformActivity`, `MoveToCoreOutcome` and `PlatformSendOutcome` gain `unattributed` (also set for a record stored before the mark that carries a group's outcome, since only such a group has one); dw-app maps it to
    `winnerKnown: false` (absent otherwise). Only the display changes: no state, amount, hold or refusal does. The
    host titles each such row "settled with another payment or move" by its kind and shows the group's debit on the
    newest row only. `move_to_core_quote` plans beside the same held record `move_to_core` signs at (a held top-up
    or registration create first, as items 103 and 104, else any record that may still execute and the read does not show reached), so the quoted credits and fee are those of the plan the exit
    signs, and refuses a plan of only some of that record's inputs as the move would (`credits.move_pending{id}`; on
    mainnet the flag). `exit_of` names the held top-up (item 103) or registration create (item 104); beside any
    other held record the move finds it as before.

108. **What a Core Max below the floor would move (version 93).** `CreditsError::BelowMinimum` and
    `ShieldedError::BelowMinimum` gain `max: Option<CoreMaxShort{duffs, left_duffs}>`: `Some` only for a Core Max
    (`FundAmount::All`) refused below the lock's floor before signing, with `duffs` the account's final coins less the
    lock's fee bound (the figure held against `min`) and `left_duffs` as `CoreMax`'s; `None` for every other
    below-minimum. dw-app carries it as data `maxMinimum{min, duffs, leftDuffs}` in place of `limit` or `number`.
    Nothing else changes: the codes, the plan, the refusal's place before any lease, grant or signature, and what a
    Max spends.

109. **Shielded's sync as the status bar reads it (version 98).** `ShieldedStatus` gains `account`
    (`ShieldedAccount`), `scan` (`ShieldedScanProgress`) and `last_pass_failed`. `account` is what the bind of the
    viewing key answered: `bound`; `binding` while a pass held the first bind back (a later read binds it);
    `locked`, `mixing_only` and `watch_only` when the vault refused the first bind's viewing key (`Locked`,
    `MixingOnly`, `NoSecret`); any other vault error is still the call's. A read binds as before: no caller gates
    differently, and `shielded_receive_address` still answers `shielded.not_synced{account}` while not bound and
    the address once bound, scanned or not. `scan` is the library's tree progress (`on_shielded_tree_progress`),
    network-wide, while a pass runs and once a batch proved the pool's size; a wallet bound after others rescans
    below the tree's size, which the library counts as already checked. `last_pass_failed` is the wallet's last
    pass's outcome this session. `PlatformChange::Shielded` is also marked for a wallet's first pass of the session
    (it establishes the account, `ready`, whatever it found), when a pass fails where the last did not, and when
    one succeeds after a failure. A wallet whose last pass failed is never idle: the next periodic pass (every
    minute) scans it even with the pool's note count unchanged.
    `shielded_sync_info` (above) answers the bar, Sync progress and
    Receive while a pass holds the note store, and `shielded_receive_address` reads a bound key's address from the
    wallet's keys before it opens the pool, so the address shows during a first scan. A pass's first batch marks
    `PlatformChange::Shielded` for every established wallet, so a running pass shows. `shielded_status.active` and
    `shielded_sync_info.active` are false in a session without Platform (`--no-platform`), where no pass runs. A
    first bind of a wallet without a seed is `watch_only` whatever the vault's state (`has_wallet_secret`, before
    the vault is asked for the key), and a bind a pass holds back answers `watch_only`, `locked` or `mixing_only`
    when one holds, `binding` only otherwise. `DashPaySyncStatus` gains `platform_enabled` and `addresses`
    (`AddressSync`: `pending` until a Platform-address pass ran for the wallet this session, then `failed` or
    `done` by its last pass); `PlatformChange::Startup` is marked when a wallet's outcome is first known or
    changes. The session goes on building the contact accounts a bring-up left queued: a drain that left work queued
    waits five minutes for the next, and `contacts_paused` says that the last one got nowhere, or that none came
    for ten minutes. With none left and a contact pass complete, `partial_accounts_pending` becomes `ready` (or `identity_scan_incomplete`) without a restart.

110. **What a Core Max below the floor leaves arriving (version 99).** `CoreMaxShort` gains `arriving_duffs`, as
    `CoreMax`'s (the account's coins not final yet), and `arriving_clears`, both from the same plan read: the read
    keeps the arriving coins as it keeps the final ones (held by the same marks), and `arriving_clears` is the plan of
    the final and arriving coins together, every arriving coin taken as final, run against the same floor: false when
    an arriving coin is held, past 50 coins in all, below the floor plus the fee bound of all of them, or with nothing
    arriving. A coin `crate::withhold` excludes that is not final yet counts in neither `arriving_duffs` nor that
    plan. The arriving coins are never planned or signed. dw-app's `maxMinimum` data gains `arrivingDuffs` and
    `arrivingClears`. As item 108, they are set only on a Core Max refused below the floor, before any lease, grant
    or signature; nothing else changes.

    Version 113 adds `arriving_block` (`Held` or `InputCap` in Rust, `held` or `inputCap` over IPC) for a
    combined plan blocked by a held coin or the 50-input limit. `other_arriving_duffs` counts arriving coins
    outside BIP44 account 0. The renderer receives these as `arrivingBlock` and `otherArrivingDuffs`.

111. **Spends from Shielded can be off (version 103).** `ShieldedStatus` and `ShieldedSyncInfo` gain
    `spends_available`, read on active and inactive networks from one source: the engine's `keyset_spends`
    switch, enabled on mainnet and testnet in this build. While
    it is false, `shielded_send`, `unshield_to_core`, `unshield_to_platform` and
    `contact_pay` from Shielded refuse `platform.unavailable` (`unhooked`), and so do their quotes
    (`shielded_send_quote`, `unshield_quote`, `unshield_to_platform_quote` and `contact_pay_quote` from Shielded;
    `keyset_closed`), each after only the refusals that already come before its source: the mainnet refusals,
    and for a contact payment the payee and the pair's lock. So does every way into the pool: a new shield and its quote
    (`shield_quote`, `shield_from_core`, `shield_payment_quote`, `shield_payment`, `shield_mixed_quote`,
    `shield_mixed_coins`) and `platform_shield_quote`
    (`keyset_closed`), and `shielded_receive_address` (`keyset_spends` before a bound key's address is read, and
    `keyset_closed` on the pool's path), before any quote, grant, address, lock or proof. `resume_shield`, Repair's
    finish of a shield lock (`ShieldLocks`), `shielded_sync`, the viewing key's bind, the balance and history are
    unchanged, so a payment to an address given out earlier still lands and shows.

112. **An unconfirmed submission is an unknown outcome (upstream SDK pins; version 104).** The upstream SDK wraps every
    wait-phase error after a submission in `StateTransitionResultUnconfirmed`, and platform-wallet reports its own
    unconfirmed broadcasts (a contact request, a shielded broadcast or spend, a masternode withdrawal, a transaction)
    as `…Unconfirmed` verdicts. The generic mapping (`From<dash_sdk::Error>` and `From<PlatformWalletError>` for
    `PlatformError`) reads all of them as `platform.broadcast_unknown`, no longer `internal` or, under the SDK's retry
    envelope, `platform.unavailable`. Where the write names no journal entry the artifact is empty and the app sends
    no `artifact` data (§2.11 `dispatch_status`, §4). A flow that classifies the error before that mapping keeps its
    own result: the registration's `settled`, a withdrawal's read-back, a move's evidence, a Built lock's re-broadcast
    (`TransactionBroadcastUnconfirmed` there waits for the network, `platform.unavailable`), the send, CoinJoin and
    shielded paths. An error that reaches the facade through `EngineError` keeps that path's code. A registration
    records the code as it recorded `internal`: a retryable `Failed` phase, whose Continue looks for the lock's
    identity before any resend. `PublicContactRequestUnconfirmed` also answers a second send or accept while the first
    is unconfirmed; it reads `broadcast_unknown` too, since the first may be out. No signature, record or code
    changes.

113. **The drain of a fork-written shielded store (Q110 110-2; version 104).** Each start drains the network's
    `shielded.sqlite`, when an earlier build wrote it, into the dispatch journal (DISPATCH_SCHEMA 12), right after the
    journal opens and before it loads, beside this start's persister open and only with a copy of the store from this
    upgrade (a verified before-upgrade snapshot or this upgrade's part-upgraded copy). Upstream's shielded store opens
    only after a drain that leaves no fork rows (none to drain, drained, or a drain finished after its retire). While
    the journal is not open, and after a drain that did not finish, the store stays closed for the session: every
    `ShieldedError` call, `shielded_status` included, is `shielded.store_closed{reason}` (`reason`:
    `no_upgrade_copy`, `in_use`, `damaged` or `failed`), the shielded passes do not run, and Core and Platform are
    unaffected; the next start drains again. The notes a drained disposition holds stay out of selection and of the
    spendable balance: the engine holds each in upstream's store from the bind and after every pass, and lifts the
    hold once the journal reads the note spent. A re-send whose transition a drained disposition names is refused
    (`admit`). No signature changes.

114. **Registration from the Shielded balance: the funding step (C4b-2; F11–F13, F16; version 104).** A
    `start_registration` with `Shielded` that passes item 94's checks writes the row (funding `shielded`, `fallback`
    one of the wallet's own Platform addresses never handed out, taken only once nothing refuses the start: each
    receive address handed out raises a durable record of the highest index handed out
    (`dp_platform_receive_handed_out`) before it is returned; every hand-out, and every fallback, first marks used
    each index below that record and each recorded fallback, derived first if a reload has not yet; then, under one
    lock of the payment account, its lowest unused address, which Receive may be showing, and the next are marked
    used and the next is the fallback, recorded durably in the wallet's local scope
    (`dp_registration_fallback/<address>`, valued its index) before it is named, with the fallbacks the wallet's
    rows name, so none is offered again and no fallback is an address handed out before it, across restarts and
    after its row is discarded. The dispatch hook marks a fallback published durably
    (`dp_registration_published/<address>`) before it names the create in the row. A row's fallback that this install
    did not give (a restored row's) counts as published, named or not: it is read alone and never given again, and a
    restored row that names no identity takes one of this install before its create. The engine marks a restored
    row's before its first evidence pass and before the row is deleted. A recorded fallback that no row names and no
    create published never left the install and is given to the next start instead, the lowest first, so starts
    dropped before their create was sent take no more of the account) and runs it; `ShieldedCheck` gains `pool_size`, checked last:
    Platform's pool must hold at least `ShieldedReadiness.pool_required` notes (250, the protocol's floor for an
    outgoing spend) before an identity create, and `pool_notes` is the count the engine read (a proved count read at
    most 5 minutes ago, else read again within 5 s; an unknown count passes, and Platform's own refusal then decides).
    `ShieldedReadiness` also gains `change`: what the notes the create selects (as the library selects them) hold
    above the denomination, which the library pays back to the wallet's own default shielded address; `None` while
    the notes cannot pay it.
    At `KeysPrepared` the step adopts a known identity only after its proved registration keys match the row's
    index. If no candidate exists, under the shielded wallet lock and a `Registration` lease it signs one identity
    create from the pool with the registration
    keys of the row's index, the row's denomination and its fallback (`PwShielded::identity_create`, the engine's only
    call of the library's create). The dispatch hook accepts that create only: one the engine did not start, a second
    one, or one whose denomination, fallback or identity id differ from the row's is refused, and while it is armed
    no other shielded spend of the wallet is sent. The hook names the identity in the row's funding (with the
    activity's height at that moment) durably before the spend's dispatch artifact, and records the dispatch after
    it; a dispatch it cannot record is settled not sent. A create the library sends again from its store records the
    dispatch first, and is refused if it cannot. The step reads the notes and their rest only once no shielded pass
    runs. A named row settles by evidence alone. The decisive Platform reads obey the SPV provenance policy.
    The engine verifies that a present identity's proved registration keys match the row's index before recording
    the create as executed and advancing to `IdentityRegistered`. An unproved index leaves the payment
    `payment_unknown`. Proved other keys end an unpadded create: another install of the seed spent the same notes
    first, for an identity at an index of its own. Once the notes read spent the engine writes its proof `consumed`,
    searches for the seed's identities, and the row adopts an identity of the seed at the row's index other than the
    one named, else fails `registration.registered_elsewhere` (not retryable). A padded create's identity cannot be
    another's, so its mismatch waits. A search that fails, or that does not find the identity named, leaves the row
    waiting, and the next pass searches again; once ten searches over at least an hour have missed it the row ends all the same,
    and no start pays for another identity until one finds it (`dp_registration_elsewhere_missing/<identity>`, in the wallet's own scope, which a backup carries).
    A verified read of a note spent, or of the identity present, is kept durably
    (`dp_registration_notes_spent/<identity>`, `dp_registration_identity_present/<identity>`): a later read that says
    otherwise is from a node behind and decides nothing, whatever the create's status.
    A `not_executed` unpadded create reads its identity first: present, it answers as above. Absent, its nullifiers are
    read. Some or all spent, the row may pay again if they were at or below the absence read, else it waits: another
    install's create of the same notes may have made the identity since. None spent counts only while neither the
    journal nor the library's scan nor an earlier verified read saw one of its notes spent, and only on a proof that the create never executes,
    never on the status alone: no dispatch was recorded; the journal's disposition is `refused` or `pruned`; or the
    engine's proof `dp_registration_proved` reads `pruned` or `failed` (the library failed it, written before the
    journal settles it: the library fails only a create that was never delivered, that the hook refused, whose anchor
    it proved pruned, or one of whose notes another transition took, which is written `conflicted`). With no such
    proof its anchor's prune decides as for an unresolved one. An unresolved create whose nullifiers are proved partly spent at height h, its identity absent at or above
    h, never executes either: it settles `not_executed` with the proof `conflicted`. A proved-unsent artifact,
    or no artifact with the row named and no dispatch recorded, clears the name (a refused send fails it,
    retryable, so it never loops; so
    does a create the hook named and then refused); an artifact executed or unresolved (the library resolves every
    failure after the dispatch, the pool floor's refusal included, `unresolved`) whose published nullifiers, the
    bundle's padding included, are all proved spent at height h with the identity proved absent at or above h
    adopts an identity of the seed at the row's index other than the one the create named, else fails the row
    `registration.refunded` (not retryable). An unresolved bundle of two or more notes has no padding, so its
    nullifiers read spent may be another install's spend of the same notes: it never claims a refund, nor does one
    settled `executed` that no proof ties to its own transition. Its identity
    proved present with the row's keys registers it; proved absent at or above h, its notes are gone whoever spent
    them, so the engine
    writes its proof `consumed` (the artifact stays `unresolved`) and the row adopts an identity of the seed at the
    row's index other than the one named, else fails `registration.payment_consumed` (not retryable). A create in
    flight, unresolved, or settled `executed` and not acknowledged (a success the library resolves unattributable)
    whose identity reads present is proved `executed`. An unresolved one
    whose anchor is proved pruned from the pool's recorded anchors at height p (they are kept 1,000 blocks), p above
    the highest proved read that found that create's anchor recorded (stored durably per transition at dispatch or
    on a later read), and none of whose published nullifiers is spent by a proved read at or above p never executed and
    never can: its artifact is settled `not_executed`, the name cleared and the row failed, retryable; its notes stay
    reserved in upstream's store until the library releases them on its own proof (the engine acknowledges no outcome
    and frees no note: upstream keeps none to acknowledge). Before either settlement the engine writes its proof durably beside
    the journal (`dp_registration_proved`, per transition; the journal's disposition columns hold only the library's
    strings). The read of the library's outcomes (`settle_outcomes`, which reads upstream's history row) never
    settles a create `executed`: a row confirmed (its notes read spent) leaves the create `unresolved`, under the
    library's `unattributable` strings, for this evidence to settle; a row failed with nothing of it held (upstream's
    own release) settles it `not_executed`; an artifact the engine settled is never read again.
    A bundle of two or more notes signed again over the same notes names the same identity: of its artifacts, one
    not settled `not_executed` answers first. Anything
    else (a dispatch recorded with no artifact, an unresolved artifact before that proof, an absence read below h, a
    failed read) is `waiting: payment_unknown`, and so stays a row whose anchor was never read recorded, or a pool so
    quiet that it keeps the anchor. With a dispatch recorded and no artifact, or a row restored from a backup
    (an artifact left when its wallet was removed here counts as none: archived, or of two or more notes and settled
    `not_executed`), the
    identity's proved presence still settles it. Absent, the anchors of the first SPV-verified read whose block is an
    hour past the row's last write are kept for that write (`dp_registration_anchors_seen/<identity>`): once a later
    one holds none of them and the identity reads absent at or above it, and at or above a height one of its notes was
    read spent at, the create can execute no more. The row then
    fails `registration.refunded`, with no refund record, when Platform holds its fallback address, and is `Unsent`
    when a read at or above that height shows it does not. The engine's reading of the library's outcomes leaves a create to this evidence: its
    unpadded spend read executed there would read here as Platform's fallback. A matching index permits registration to adopt the identity, while the
    local transition stays unattributed unless proof identifies it. An unresolved local transition whose
    nullifiers are proved spent can be recorded as consumed without being marked executed.
    While a named row has no identity, `funds_committed` is true and `discard_registration` is refused. A fallback
    arms, after its proof and under the Platform move lock taken after the shielded wallet lock, a
    `RegistrationRefund` record of the denomination at the fallback address (`FromShielded` source `registration`);
    it absorbs the rise of the first read that covers the fallback unless the baseline already recorded a funded
    fallback after the create was named. Activity reads the fallback even while the create may still refund,
    so an unrelated credit can get an `Incoming` row before it is spent. A proved refund claims at most its own
    expected amount. A rise above the refund it can claim is `Incoming`.
    A read that misses the fallback keeps its refund attribution pending. `RegistrationStatus` gains `from_shielded`, true
    for a row whose stored funding is `shielded`. After a restart a named row waiting `payment_unknown` runs again
    only on a `resume_registration` with no grant, which checks its evidence and signs nothing. The funding is on for
    every network, mainnet included. Turned off in Settings (`platform.feature_off{feature: "shielded_registration"}`),
    the quote, the start, and the resume and funding step of a row not yet named are refused before any read, grant
    or write; a named row still settles by evidence. Every proved read of the wallet's Platform addresses names a
    fallback a create published in a request of its own, so from then on no node is shown it with the wallet's other
    addresses; before that it is read with them, as any address of the account. While `spends_available` is false (item 111), a `Shielded`
    request's quote and start refuse `platform.unavailable` when the account's facts are read: after the label
    checks and the names' costs, before the readiness reads, the grant and the fallback (on a network where Platform
    is off or below activation, readiness reports that instead). The funding step refuses the same way before its
    lease (`unhooked`); a named row still settles by evidence. Top-ups from Shielded and the Platform-address funding on mainnet
    are unchanged.
115. **A way out of a held Platform send, and the cancel that pays no one (#762; version 107, reworded in 109).** A send that Platform
    neither executed nor refused for good held every move and send of the wallet. Its way out is "Move to Dash
    wallet": `move_to_core_quote` beside it names it in `exit_of` and plans on its inputs only, and `move_to_core`
    with that `exit_of` signs a `ToCore` at its exact inputs and nonces, as a top-up's exit (item 103). A plain move
    beside it stays `credits.move_pending{id}`. Of the send and its exit only one executes; the exit's withdrawal
    document says which, read as a top-up's exit's: present, the exit is `Done` and the send `Failed`; read absent at
    or above the height the nonces were proved taken, the send is `Done` and the exit `Failed`; otherwise both hold.
    A held `ToCore` or `ToContact` gains a cancel (`platform_cancel_quote`, `platform_cancel`): a transfer of its
    exact inputs to the wallet's own Platform address, settled by that record's own document (a payout's group as
    C-funding P8 settles it, the cancel the winner once every withdrawal's document is proved absent). A cancel is
    never offered beside a record that leaves no document (a send, a top-up, a registration create, or another
    cancel): two such members of different terms at one key leave no proof of which executed, so `move_to_core`'s
    and the cancel's `blocks` refuse any group with two of them of different terms, and the settlement settles
    nothing for a group with two of them of different terms (defensive). A
    send's identical retry beside its exit is one more document-less member of the same terms: when the send's side
    executed, the newest of them is `Done` and the other `Replaced`; when the exit did, both are `Failed`. The quote
    and confirmation of a new send refuse inputs that cannot fund that send's own exit (`platform.insufficient_credits`).
    This admission check applies under the protocol version used to plan the send.
    The exit pays no one but the wallet, so it passes the mainnet flag (item 106) beside a held record, and so does a held cancel's exact re-send; no new cancel is offered or signed there, and the held withdrawal or payout waits for its document.
    A build before version 107 settles a send and its exit, or a withdrawal and its cancel, on nonces alone, so both
    are stored with `kind` `to_contact` and their own kind given back by `exit_of` (the send's id) or `cancel_of`:
    such a build settles a payout's group only on a withdrawal's document and otherwise holds it. An exit of a
    top-up is stored as itself. Each also carries its link in its id (`exit-of-<send id>-at-…`,
    `cancel-of-<record id>-at-…`), which such a build keeps when it rewrites the row without the fields: this build
    reads the link back from the id, and a row whose fields disagree with its id stays a contact payout with no link,
    settled only on a withdrawal's document. While any group waits on evidence after its nonces were proved taken,
    its inputs are not compared for activity rows: the member that settles carries the fall. A proof showing one
    signed nonce taken and another still unused fails every member without attributing a debit. A payout's group
    additionally waits for its withdrawal documents. If exits of that group share a proved withdrawal document
    but differ in terms, the newest represents the group's unattributed result. The payout's own document takes
    priority. A cancel that never executes is a hold of its own. Its exact re-send, which the quote offers on the held
    cancel's terms, resolves a cancel that was lost, never reached Platform, or was refused for a while (a node's
    error): once the re-send or the withdrawal or payout beside it executes, the nonces are proved taken and the
    group settles on its documents. A cancel whose terms Drive refuses for good stays held while the withdrawal or
    payout beside it may still execute, and while it holds, the wallet's other Platform sends and moves and the top-up
    from Platform addresses are refused (`credits.move_pending`). Only a later network protocol can refuse those terms.
    This build still signs under the protocol version its SDK holds — the newest one it has seen and knows, never one
    past what it knows — so a re-send cannot resolve such a cancel: its way out is the exit beside the held cancel,
    "Move to Dash wallet" (#1006; version 110, below), which that refusal leaves open. A repin that changes the rules
    for address transfers or withdrawals checks this again (below).
    Both rely on Drive refusing a transition at a taken nonce unpaid, and on no `BumpAddressInputNonces` for a
    transfer, a withdrawal or a top-up from addresses, at the pinned platform revision (as item 103 does); a repin
    checks both again. A repin that changes the rules for address transfers or withdrawals also either ships the exit
    beside a held cancel (#1006) or shows that a held cancel's exact re-send still passes the transfer's pre-check.
    A repin reruns `platform_address_signatures_pass_the_pinned_witness_check` to verify that the vault's compact
    P2PKH witnesses use low S and a compressed key header and pass Platform's verifier.
    A held cancel has a way out beside its exact re-send (#1006; version 110): "Move to Dash wallet".
    `move_to_core_quote` beside a held cancel that is not `Pending` names the cancel in `exit_of`, plans on its inputs
    only, and pays the first unused receiving address that no withdrawal or payout at those inputs pays, other than
    the exits of the cancel and of its identical re-sends (a second exit may pay the first one's address, whose
    document it then shares), so each of them leaves its own document; `move_to_core` with that `exit_of` signs a
    `ToCore` at the cancel's exact inputs and nonces, and is `credits.quote_changed` with nothing signed once the
    cancel no longer holds or when `to` is an address one of them pays (compared by its payout script). A plain move
    beside it stays `credits.move_pending{id}`. A held identical re-send of the cancel (a transfer cancelling the same
    record on the same terms) that Platform answered refuses neither the quote nor the exit; one still `Pending`
    refuses both, as does a held cancel of other terms or of another record (`credits.move_pending{id}`). The group then holds the withdrawal or payout W, its cancel C (and
    any of C's identical re-sends) and the exit X, and C's terms are still the only ones at the key that leave no
    document: `blocks` lets X follow C's terms, and their identical re-sends, only. Of the three only one executes,
    settled on the documents: X's present, X is `Done` and W and C `Failed`; W's present, W is `Done` (a payout's
    group as C-funding P8 settles it); every withdrawal's document proved absent at or above the height the nonces
    were proved taken, C is `Done` (of C and its re-sends the newest, the others `Replaced` beside a move, `Failed`
    beside a payout); otherwise all three hold. X is stored as a send's exit is (`kind` `to_contact`, `exit_of` C's
    id, id `exit-of-<C id>-at-…`): a build of version 107 settles the group as this one does, and a build before it
    holds it unless a withdrawal's document settles it. A held withdrawal or payout that has no cancel (its amount
    below a transfer's least output plus the cancel's fee band: `platform_cancel_quote` and `platform_cancel` refuse
    it, `credits.send_out_of_range`, nothing signed) is named in `exit_of` too; its exit signs its exact inputs and
    nonces and is stored and settled as a move beside a held withdrawal or payout always was. Beside one that has a
    cancel the move is unchanged: unnamed (`exit_of` `None`), all of its inputs at its nonces. `move_to_core` decides
    which again at its own read: a named exit of a withdrawal or payout whose cancel is offered there, or an unnamed
    move beside one that has none there, is `credits.quote_changed` with nothing signed and the grant kept. The exit
    passes the mainnet flag as a send's exit does, and the restore's Platform hold refuses it as any move
    (`platform.restored`, nothing redeemed or signed). A repin that changes the rules for address transfers or
    withdrawals checks that a held cancel's exact re-send or its exit still passes its pre-check under them.

116. **Max from Shielded is the whole balance (owner ruling 2026-12-13).** One shielded transition spends at most six
    notes (`shielded_bound::max_notes`), so Max on a balance of more notes moved only part of it. `shielded_move_quote`,
    `shielded_move`, `shielded_move_finish`, `shielded_move_dismiss`, `shielded_moves` and `shielded_most` (§2.13) move
    the balance to the wallet's own Dash wallet or Platform address in up to 24 transitions (eight until #2474), quoted, reviewed and
    authorised as one transfer: one `PlatformOp` grant of the total (the vault's approval total and quick-unlock limit
    apply to it as to any spend), one lease, each transition charged to it. The record (`shielded-move:<id>`, version
    2, in the wallet's local scope, which a `.dwbackup` does not carry: a restore revives no move) keeps each
    transition's account (account 0 or an identity's tip account; a record written before the field reads as account
    0's, and no release wrote one), amount, fee, the nullifiers of its notes and, once handed off, its activity row's
    id. The balance moved is every account the library spends from (`spend_sources`); each transition spends one
    account's notes, and its quote, its check under the hold and its send read that account alone, so a transition
    that account cannot pay is refused before the grant is read and is never paid from another. A transition is
    `done` once noted done or, handed off, once all its notes read spent; `pending` while handed off and none of its
    notes is free; `ready` while all its notes are free; otherwise `blocked`. "Handed off and all spent" is the move's
    own transition: every spend of the wallet (`arm_checked`, the pool-funded create) first notes planned again, under
    the wallet lock and the held passes, each handed-off transition whose notes read free
    (`shielded_move::settle_for_spend`), so no other spend takes notes a move counts as its own. A transition signs
    only when the record's address is the wallet's own (a Core address its keys derive, its own Platform address of
    the network; else `shielded.invalid_address`, checked at every transition and in a finish before the grant is
    read: no address, or one of another network, stops the move; an address of the network that the wallet's keys do
    not derive now, a Core address a reload has not resolved yet (#2275's class) or a Platform address not among the
    account's addresses read now, leaves it waiting, `can_finish` false and the view's `resolving` true, until they do; a Platform address is checked
    against the account's addresses as they are, never by deriving a new one), the fee of its notes is still the
    reviewed fee (else the move stops), and the selection under its hold is exactly its record's notes and amount. A resumed transition so never sends one that left already
    (its notes are not free, or Platform refuses their nullifiers); a note spent elsewhere stops the move before that
    transition is signed, the rest still in Shielded; another selection while all its notes are free (a note received
    since: the library chooses the notes itself) leaves the move unfinished. A finish runs only the record's
    transitions under a grant of at least what is left of the reviewed total. A view's `left_credits` is what of the
    notes of the transitions not done is still free now. The record carries a tag (`tag`, hex): HMAC-SHA256, under a
    key HKDF-SHA256 derives from the wallet's seed for move records alone (`ShieldedSpendKey::move_record_tag`, bound
    to the wallet id), over what the review fixed: the version, id, destination kind and address, creation time and
    each transition's account, amount, fee and notes; not what a run notes as it goes (each transition's note and
    activity row, the dismissal, the opening flag), which a listing or a dismissal rewrites with no key. The lease's
    shielded spend key derives it, so it is the same from a lease's own key as from the vault's. `shielded_move` tags
    the record once its first transition's lease is begun, before the record is first written; `shielded_move_finish`
    checks it under the lease its grant begins, before its first transition is handed off. A record whose tag does not
    verify is `invalid_argument` with nothing signed (the lease ends and gives its charge back to the signing window
    as any refused move does; the grant is spent), is marked `shielded-move-forged:<id>`, and reads `unreadable` from
    then on. A record of another version (version 1, which no tag covered, included), one with no tag, and one whose
    step count is not 1 to `MAX_TRANSITIONS` or whose amounts and fees do not sum without overflow
    (`MoveRecord::totals`) read `unreadable` at once. An unreadable record is never run, holds no note (what it planned
    stays in Shielded, free for a new move), and dismissing it leaves it as it is and lists it no more. A move an
    older build left unfinished at the upgrade so reads `unreadable`: the user dismisses it and moves the rest again.
    Each transition records its own activity row: the library's record of a
    pending one, else the one row new since its hand-off that is outgoing, of the move's kind, to its address and
    spending its notes where the row names them, never a row that came meanwhile (a payment received during the pass
    after the call). A transition handed off or done with no row noted (the app quit during its library call) is given,
    at the next read, the one row that is outgoing, of the move's kind, to its address and spends exactly its notes,
    and no other transition's; with none or more than one it stays without. A view whose address cannot be read (an
    error, not a refusal) keeps its line and Finish, which reads it again. Arming a transition settles every record, the
    running move's too: a record that gained only activity rows since the move read it is carried on from as stored,
    never stopped on. A move of more than one transition ends its lease when its call ends, a lease passed in as its
    grant as well as one it redeemed (a plan of one transition is the ordinary unshield, which leaves a caller's lease
    to the caller); under a signing-window grant it gives back to the window what its transitions not handed off take, fee
    included, at most the lease's credits (`Vault::return_window_charge`), so a finish's grant of the rest does not
    count it twice.
    A new move's record notes its opening transition in flight from the write before its hand-off until the write that
    notes its outcome. While it does and that transition's notes read free, the transition never went and the move
    reads `stopped`, never `unfinished`: derived from the notes, never written as dismissed, so an opening that went
    after all (its notes spent) reads `unfinished` and only the rest runs (#2411). A listing while a move of the wallet
    runs (a move or a finish, which hold the shielded wallet lock) reads any handed-off transition whose notes read free
    `pending` (it may be with the library; nothing to finish); while anything else holds the lock (another listing, a
    spend) it reads as an idle read would, without settling. A settling read (one that
    holds the lock, with the journal read and no spend of unknown result marked) that finds the opening's notes free
    notes it `Planned` again, as any handed-off transition: a later spend of those notes then reads as another's, and
    the move stays `stopped`. A read that does not settle keeps it in flight, so a move whose notes read spent by the
    next settling read reads `unfinished` and a finish sends the rest. A record without the note (written before it)
    reads as before.
    Pay's sends from Shielded, the two-step payment and top-ups stay one transition.

    **The ceiling of transitions.** A move plans at most `MAX_TRANSITIONS` (24) transitions when its lease signs with
    the vault's key (the vault unlocked, or unencrypted), and at most `MAX_TRANSITIONS_OWN_KEY` (5) when the lease
    holds its own copy of the key (a locked vault opened for the payment alone by a passphrase, PIN, Touch ID or
    Windows Hello), because that key lapses 120 s after the redemption (E0-04 `key_ttl`). Measured on testnet at
    protocol 15 (2026-12-13): a transition of six notes takes 17.5 to 24.0 s (about 21 s, the hold and the pass
    before it included), one of a single note about 8 s; a transition armed before the key lapses completes, so the
    arms fall at about 0, 21, 42, 63 and 84 s, and a sixth at about 105 s is too close to 120 s on a slow day. Quotes
    and Max read the ceiling from the vault's state now (`shielded_move::ceiling`); the move itself from its grant (a
    lease's or vault grant's own key, `Vault::grant_holds_key`). The vault's key has no lifetime of its own, so its
    ceiling bounds how long one move runs: 24 transitions, 144 notes, about eight and a half minutes (eight, about
    three, until #2474, which left a balance of 66 notes of 0.1 to a second move). Two things follow from that
    length, listed below. Beyond the ceiling a line under the
    amount says the most one move takes, and with that amount filled what later moves would move
    (`ShieldedMost::rest`); an amount above it is refused before anything (`shielded.too_many_notes` naming it when more moves would take it,
    else `shielded.insufficient_funds` whose figures give what every note moves). At the move, an
    amount a vault-key move would take but this one cannot (the vault locked after the review) is
    `shielded.too_many_notes` whose `most` is what this move can take ("move up to … first, then the rest"). The
    key-lifetime rule is unchanged.

    **Disclosed limits.**
    - A move holds the wallet's shielded lock while it runs: another shielded spend or shield of the wallet, and
      closing or removing it, wait for it, up to about eight and a half minutes (about three before #2474).
    - Auto-Lock on a computer counts input only, not a move's progress: a move longer than the chosen time (five
      minutes is about 15 transitions) with no input meanwhile ends unfinished when the lock revokes its lease. The
      rest stays in Shielded and Home offers Finish, as for any interrupted move.
    - A finish runs the whole recorded remainder under the grant it is given: a remainder of more than five
      transitions finished under a lease's own key needs a second Finish once that key lapses. No funds move twice.
    - Another install of the same recovery phrase that spends the notes of a transition this install handed off and
      then crashed on, before this install settles it, makes that transition read as moved here: attribution only,
      the funds are the same wallet's.
    - A move waiting on a received note (`can_finish` false) keeps its record and Home's line until that note is
      spent, the move finishes, or the user dismisses it; once its notes are spent elsewhere it reads stopped and is
      pruned with the others.
    - A writer of `app.sqlite` can still re-note a step of a tagged record done or sending, to show a "moved" figure in
      History that never moved (display only; the notes decide each step's state), and can undo the dismissal of a
      tagged move or clear its opening flag (a refused or never-sent opening then reads `unfinished` again), which a
      finish then runs only as the user reviewed it (to its own address, at its reviewed fee, its own notes, under a
      grant). Neither flag can be made one-way without a key at the dismissal.
    - A record whose tag is present but does not verify reads as it says (its address shown) until a finish checks it:
      a listing has no key to check it with.
    - A move whose address (Core or Platform) the wallet's keys do not derive now waits with no Finish until they do;
      Home's line says Syncing. For a record naming an address the keys never derive (a funds-less own one, or a
      forged one), that is for good, with "To {address}" shown until ×. Waiting never pays.
    - The signing window's give-back trusts the library's rule that a transition it refused sent nothing.
    - History can show an open move's whole amount and, beside it, the own row of a transition that has no activity
      row noted (display only; #2312).
    **What a record could be made to do before its tag (residual recorded 2026-12-14, closed by the tag on
    2026-12-17).** A move record was plain JSON in
    `app.sqlite`. With every check above, something that can write that file but cannot open the vault can still have
    the wallet move the user's own free notes to the user's own Dash wallet or Platform balance: in amounts the
    library would pick for itself, at the protocol fee, and without a prompt only where the vault already issues a
    credential-free grant (the signing window with "ask every payment" off, up to its sealed limit; or an unencrypted
    vault). Everywhere else Finish asks. That is a loss of privacy and intent (a Shielded → transparent link the user
    did not ask for), not of funds. An interrupted move finishes with no action across restarts, by the owner's rule.
    Three ways to close it were weighed; the first is built (above):
    - a MAC on the record with a key the lease signer derives from the seed for this purpose (HKDF), usable from a
      lease's own key as from the vault's: `start` tags the record under its lease, `finish` checks the tag after
      redeeming its grant and before the first transition. About a day (a dw-vault signer API, the engine plumbing,
      tests); a forged record then costs one window charge (a redeemed grant is not refunded). The vault's
      `seal_wallet_data` does not serve: it needs the full data key resident, which a locked vault opened for the
      payment, or a PIN or biometric unlock, does not have;
    - the quiet finish only for moves this install started in this session, every older one by the user's Finish;
    - the destination shown on Home's line and in Finish's prompt, so a user who is asked sees where the rest goes.
    With the tag, a forged record runs no transition; it costs the grant that finish redeemed.
117. **A payment's move waits for the sync.** A payment from another balance first moves Dash to the wallet's own Dash
    wallet, then pays from there. With SPV off the wallet never sees that Dash come in, so the payment can never
    follow. `unshield_to_core` and `move_to_core` take a `MovePurpose`, `shielded_move` to the Dash wallet a `MoveFor`,
    whose `Purchase` (a gift card order's, #2688) is a payment too: its order is linked only after that answer. For
    `Payment` each is `platform.sync_not_ready{state}` unless SPV runs, with or without peers, and dash-spv's own loop
    with it: that can fail while its client stays started (`stopped`; Home shows it too). Nor may a rescan refuse the
    wallet's own spends (`replay_guard`, the rule every spend has). That is asked at once
    and again as the grant is redeemed: the grant is kept, nothing is recorded, proved or signed. A move of several
    transitions is asked with its first one alone and then runs to its end, as the user's own would. The rescan is
    asked a third time right before that transition leaves (from Shielded: by the dispatch hook, once it is proved):
    one that began since then refuses it too. Nothing is sent, though the grant is spent; Activity keeps a move from
    Shielded as refused, as any spend its hook refuses. From the second
    answer until the grant is redeemed nothing stops SPV (`platform.lifecycle`, held for the redeeming alone, never
    for the proof or the broadcast); that check never waits for the guard, and a guard someone holds reads as
    `starting`, or as `checking` while a restart looks through the stored blocks. `Own`, the user's own move and the
    finish of an open one, asks nothing: it may go while the sync is off, and the wallet shows it once the sync
    runs again. A host that leaves the purpose out means `Payment`.
    `NetworkSession.payment_sync(wallet)` says the state before anything is approved: `ready`, `starting`, `checking` (it
    starts, or starts again, and looks through the stored blocks first, which can take minutes), `stopped` (nothing
    starts it), `rescanning` (the wallet is scanned again, which can take hours), `rescanInterrupted` (the user stopped
    that part way) or `rescanFirst` (coins a chain reorganization gave back are held until a rescan).
    `onHold`: the host keeps the sync off, or is about to (item 118).
118. **No hold stops the sync between a payment's two steps.** A phone stops SPV by itself when its connection begins
    to cost, a payment that waits for its Dash must not lose the sync by that. The host says `payment_waits` before the
    move, or before the wait where an earlier payment moved the Dash; it is asked as a move is, and noted under the same
    guard. The wait ends when the draft's broadcast has answered, whatever it said, when its prepare fails, it is
    abandoned or closed (`TxDraft` ends it by itself), when Send's second step has answered (not with an answer that a
    later pass tries again) or only the user can send it, when the vault locks, when the page is loaded again
    (`no_draft_waits`), and eleven minutes after its move went out, by the clock that goes on while a phone sleeps. A
    payment being handed to the network counts by itself, through a lock and past that time. `hold_sync` takes
    `platform.lifecycle`, looks and stops in one step, or answers `false`. From its first moment until
    `set_sync_on_hold(false)` no other payment begins, of the same wallet either
    (`platform.sync_not_ready{onHold}`): one payment holds a stop back, never a chain of them. The user's own moves
    neither wait nor are refused. `stop_spv`, which the user asks for, looks at none of this.
119. **A registration that would spend too many coins.** `RegistrationQuote` gains `too_many_coins`: for `CoreBalance`
    funding, the lock would need more than 50 of the wallet's coins. The quote doesn't refuse it, as its `grant` also
    sizes the one that finishes a lock already sent. `start_registration` refuses it (`invalid_argument`, with the
    advice to combine the coins first) and so does the funding step (a retryable `invalid_argument` failure); a top-up's
    quote refuses it itself. Hosts show the advice in place of Confirm, and on Continue of a row that hasn't paid.
