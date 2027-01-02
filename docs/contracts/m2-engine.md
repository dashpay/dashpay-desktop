> The Swift binding this contract names (dw-ffi, the generated `DashWalletCore.swift`, the `Sources/…` targets)
> and its Swift side (`m2-swift.md`) are retired; they are in git history (the Swift code before #1916).

# M2 engine contract (`dw-ffi`)

Status: **contract**, 2026-10-06. Milestone M2 "dash-qt L1 parity" (DESIGN-opus §5.1). Code:
`rust/crates/dw-ffi/src/api/{multiwallet,tx_actions,fees,tools,console,compat,backup,psbt,vault_m2,desktop}.rs`
plus the additions to M1 enums listed in §5. Generated Swift: `Sources/DashWalletCore/Generated/DashWalletCore.swift`.
The Swift side was `m2-swift.md` (retired). Everything in [`m1-engine.md`](m1-engine.md) §1 (conventions)
still applies.

Every M2 call exists in the FFI now. Each stub first does what the finished call will do before any work:
parses its wallet id, txid and outpoints (`invalid_argument`) and checks the session (`network_not_open`). Then
it returns its domain's `NotImplemented { call }`, where `call` is `"<Object>.<method>"` or the free-function
name. No call fakes success. Two calls hold behaviour already: `parse_psbt` refuses input over 100 MiB
(`psbt.too_large`), and `desktop_quick_unlock_provider` returns `Unavailable`, which is the truth until slot B
ships. Implementers replace the stub body. They do not change a signature without updating this file,
m2-swift.md and the generated bindings in the same change. `rust/crates/dw-ffi/src/api/m2_tests.rs` tests the
stubs and checks the §4 codes against this file.

## 0. Owners

| Owner | Scope (paths) |
|---|---|
| **R1 engine-tools** | `dw-engine` (multiwallet, history actions, fees, tools, notifications, rescan), new crate `dw-console`, FFI `multiwallet.rs`, `tx_actions.rs`, `fees.rs`, `tools.rs`, `console.rs`, the `NewTransactions` / `WalletLoadChanged` events |
| **R2 compat** | `dw-compat` (dump, walletdat, export), new crate `dw-psbt`, `dw-engine::backup`, FFI `compat.rs`, `backup.rs`, `psbt.rs`, the regtest `restore` suite and §4.4 items 1–3 of DESIGN-opus |
| **S1 desktop services** | `dw-vault` slot B and recovery (`vault_m2.rs`, `enroll_quick_unlock`), new crate `dw-desktop` (FFI `desktop.rs`), `Sources/PlatformServices*`, `Sources/WalletRuntime` (adapters for every M2 protocol), `Sources/DashKit` mappings of the M2 calls |
| **V1 view models** | `Sources/WalletFeatures/**` (m2-swift.md §3) |
| **U UI** (later phase) | MacUI and CrossUI screens for all of the above |

S1 writes the WalletRuntime adapters and DashKit wrappers for every engine call here: the protocols in
m2-swift.md are the boundary, so V1 works against fakes until an adapter lands. R1 and R2 test through
`dw-engine`, the FFI and regtest. They do not edit Swift.

## 1. Item → owner

Primary owner first. "+" = supporting owner. Every item also needs U (MacUI + CrossUI screens) unless it has no
screen. Checklist text: research 02 §22 (QT) and research 03 §4 (IOS).

| Item | Area | Owner | Engine / service surface |
|---|---|---|---|
| QT-001 | single instance + URI hand-off | S1 + V1 | `acquire_single_instance`, `forward_to_primary`; macOS LaunchServices; `SingleInstanceCoordinating` |
| QT-004 | data-dir chooser, free-space check | S1 + V1 | `DataDirectoryInspecting` (Swift) |
| QT-005 | splash with phases, Q quits | S1 + V1 | `StartupProgressing` (Swift) |
| QT-006 | CLI flags (`--min`, `--resetguisettings`, `--lang`, `--windowtitle`, `--datadir`, network) | S1 | `LaunchOptions.parse` (Swift) |
| QT-007 | corrupt settings Reset/Abort | S1 + V1 | `SettingsStore.recoveredFromCorruption` (M1) + `OptionsProviding.reset` |
| QT-008 | shutdown window | S1 + V1 | `ShutdownCoordinating` (Swift), `Engine.shutdown` (M1) |
| QT-009 | autostart with `--min` | S1 | `set_autostart` / `autostart_enabled`; macOS hidden (dash-qt parity) |
| QT-011 | title + window geometry | V1 | `ShellModel` (Swift) |
| QT-012 | tab bar + shortcuts | V1 | `ShellModel` |
| QT-015…018 | File / Settings / Window / Help menus | V1 | `ShellModel.menus` |
| QT-019 | drag-and-drop URI | S1 + V1 | `parse_payment_uri` (M1) |
| QT-021 | HD status icon | V1 | `WalletInfo.hd` (M1) |
| QT-022 | lock icon, 4 states | V1 | `VaultStatus` (M1) |
| QT-028…030 | tray icon/menu, minimize to tray / on close | S1 + V1 | `TrayIcon`; macOS `MenuBarExtra` |
| QT-031…033 | tx notifications, batching, CoinJoin suppression | S1 + R1 | event `NewTransactions`, `tx_notices`; `SystemNotifying` |
| QT-035 | watch-only balance column | R1 + V1 | balances of watch-only wallets (§5), `TxRecord.involves_watch_only` |
| QT-040 | alert banner | R1 + V1 | `warnings` |
| QT-057, 058 | fee targets, fee caps | R1 + V1 | `fee_policy` |
| QT-068…071, 073 | coin control dialog, menu, CoinJoin filter, custom change | V1 + R1 | `utxos`, locks (M1), `coin_selection_summary` |
| QT-072 | size/fee estimate | R1 + V1 | `coin_selection_summary` |
| QT-074 | spent coins unselected | V1 + R1 | `CoinSelectionSummary.unavailable` |
| QT-075 | dust protection + "Unlock dust UTXO" | R1 + V1 | `set_dust_protection` (M1), `TxDetailExtras.dust_locked_outputs`, `DustReceive` records |
| QT-076…079 | PSBT controls, create unsigned, load, operations dialog | R2 + V1 | `TxDraft.create_unsigned`, `parse_psbt`, `analyze_psbt`, `sign_psbt`, `broadcast_psbt` |
| QT-086 | all 19 tx types | R1 | `TxType` of `history_page` (§5); display strings are V1's |
| QT-088 | watch-only column, brackets | V1 + R1 | `TxRecord` (M1) |
| QT-090 | context menu (copy raw / full details) | V1 + R1 | `TxDetail.raw_hex` (M1), `tx_detail_extras` |
| QT-091 | abandon / resend | R1 + V1 | `abandon_transaction`, `resend_transaction`, `TxDetailExtras.can_*` |
| QT-092 | every details field | R1 + V1 | `tx_detail` (M1) + `tx_detail_extras` |
| QT-093 | CSV, exact bytes incl. watch-only column | R1 + V1 | `export_history_csv` |
| QT-095, 096 | address book CSV export + QR | V1 | M1 calls; CSV is a two-column Swift writer |
| QT-101 | multiwallet open/close/load-on-startup | R1 + V1 | `wallet_load_states`, `load_wallet`, `unload_wallet`, `set_load_on_startup`, event `WalletLoadChanged` |
| QT-106 | wallet.dat restore (SQLite; BDB M6) | R2 + V1 | `inspect_wallet_file`, `import_wallet_dat` |
| QT-107 | dumpwallet import (HD) | R2 + V1 | `import_dump_wallet` |
| QT-108 | hdseed / listdescriptors import | R2 + V1 | `import_key_material` |
| QT-109 | export for dash-qt | R2 + V1 | `export_for_core`, `core_mnemonic_compatibility`, `Vault.reveal_mnemonic` (M1) |
| QT-110 | backup wallet to a file | R2 + V1 | `backup_wallet`, `restore_backup` |
| QT-114 | watch-only wallets | R1 + V1 | `import_watch_only` |
| QT-116 | automatic backups, "Show Automatic Backups" | R2 + V1 | `automatic_backups`, `backup_policy`, `Notice{BackupFailed}` |
| QT-117 | rescan birthday/full with progress + cancel | R1 + V1 | `rescan` (M1), `rescan_progress`, `cancel_rescan` |
| QT-135…141 | Options dialog, tabs, appearance, reset | V1 + S1 | `OptionsProviding` (Swift); dust/backup/fee settings via engine calls |
| QT-143 | Information tab | R1 + V1 | `node_info` |
| QT-145 | console (local) | R1 + V1 | `console_execute`, `console_commands`, `console_redact` |
| QT-147 | peers table, ban/unban | R1 + V1 | `peers` (M1), `disconnect_peer`, `ban_peer`, `unban_peer`, `banned_peers` |
| QT-148 | repair: rescan / reset chain data | R1 + V1 | `rescan`, `reset_chain_data` |
| QT-150 | OS URI registration, Open URI dialog | S1 + V1 | `register_uri_schemes`; Info.plist / `.desktop` / WiX |
| QT-153 | help, about, CoinJoin info | V1 | `core_version` (M1), `LaunchOptions.helpText` |
| IOS-005 | backup reminder 24 h after first funds | V1 | `BackupReminderTracking` (Swift) |
| IOS-006 | screen-capture guard on Windows/Linux | S1 | `set_window_capture_excluded`; Linux banner |
| IOS-009 | existing-wallet detection, Keep / Delete All | V1 + R1 + S1 | `Engine.existing_networks`, `Vault.destroy` |
| IOS-011 | biometric enrollment, default 0.5 DASH limit | S1 + V1 | `enroll_quick_unlock` (M1 stub), `quick_unlock_policy`, `BiometricKeyStoring` |
| IOS-014 | forgot passphrase (passphrase model) | V1 + S1 | `Vault.recover_with_mnemonic` |
| IOS-015 | auto-lock timer | S1 + V1 | `AutoLockControlling` (Swift) → `Vault.lock` (M1) |
| IOS-016 | spending confirmation + biometric limit, enforced in Rust | S1 + V1 | `set_quick_unlock_spend_limit`, `vault.quick_unlock_limit_exceeded` |
| IOS-025 | shortcut bar | V1 | Swift only |
| IOS-027 | history by day | V1 | `history_page` (M1) |
| IOS-028 | history filters | V1 | `HistoryFilter.categories` (M1) |
| IOS-029 | rich rows | V1 | `TxRecord` (M1); merchant/contact icons M4/M5 |
| IOS-030 | grouped CoinJoin rows | V1 + R1 | `TxType` CoinJoin values (§5) |
| IOS-031 | tx details | V1 + R1 | `tx_detail` + `tx_detail_extras`; Insight fee lookup is M5 |
| IOS-032 | detail actions: copy txid, explorer, raw hex | V1 | `TxDetail.raw_hex` (M1); explorer URLs are settings |
| IOS-034 | remove unconfirmed + drop & rescan | R1 + V1 | `drop_unconfirmed`, `abandon_transaction` |
| IOS-043 | QR from image file / clipboard (webcam M6) | S1 | `decode_qr_codes`; `QRImageDecoding` |
| IOS-048 | URI OS registration | S1 | as QT-150; parser done in M1 |
| IOS-104 | local currency list (rates M5) | V1 | Swift only |
| IOS-105 | notifications toggle reflecting OS permission | S1 + V1 | `SystemNotifying.authorization` |
| IOS-107 | About + tech info | V1 | `node_info`, `core_version` |
| IOS-108 | security menu | V1 | M1 vault calls + quick unlock |
| IOS-109 | wipe with phrase confirmation | V1 + S1 | `remove_wallet` (M1) per wallet, then `Vault.destroy` |
| IOS-110 | multi-wallet management | V1 + R1 | as QT-101 + `rename_wallet`/`remove_wallet` (M1) |
| IOS-111 | xpub export | R1 + V1 | `account_xpub` |
| IOS-112 | export logs | S1 + V1 | `Engine.export_logs` |
| IOS-113 | sync info, rescan options, birth height, drop unconfirmed | R1 + V1 | `rescan`, `rescan_progress`, `set_birth_height`, `drop_unconfirmed` |
| IOS-116 | local notifications (tx) + deep links | S1 + R1 | as QT-031; `DesktopNotifier` |
| IOS-117 | tray companion | S1 + V1 | `TrayIcon`; macOS `MenuBarExtra` (M1 partial) |
| IOS-121 | testnet faucet shortcut | V1 | web faucet link only; the in-app PoW faucet is AppServices work (M5), shown as unavailable until then |

## 2. Calls

Status of every call below: **stub** (typed `NotImplemented` after the argument and session checks), except
where noted. **R2 (§2.6–2.8) works**: see the status notes under those tables.

### 2.1 Wallet lifecycle (`multiwallet.rs`) — owner R1

| Call | Kind | Semantics | Errors (besides common) | Serves |
|---|---|---|---|---|
| `Engine.existing_networks()` | async | `[NetworkDataInfo { network, directory, has_wallet_state, has_vault, has_os_store_key }]` for every network with data under the root. Reads files and the OS store; opens nothing. | — | IOS-009 |
| `NetworkSession.wallet_load_states()` | sync | `[WalletLoadState { wallet_id, name, custom_name, dpns_username, loaded, load_on_startup, watch_only }]`, creation order. `dpns_username` is available only while the wallet is loaded. | — | QT-101, IOS-110 |
| `load_wallet(id)` / `unload_wallet(id)` | async | dash-qt Open / Close Wallet. Unload stops tracking, drops the wallet from memory, abandons its unsent `PreparedTx`s and keeps its data. An unloaded wallet is absent from `wallet_infos` and wallet-scoped calls return `wallet_not_found` for it. Load resumes the scan from its last processed height, or from lower when its blocks may have changed since; sends and signing wait until that scan is back. A start that opens a wallet somebody had closed does the same. That it was closed is stored first: where that fails, the call changes nothing (`storage`). Both idempotent; emit `WalletLoadChanged`. Unload is refused while the wallet holds a shielded spend whose result is not known (m4 §2.13, DEC-1046): unloading would delete its stored transition. | `wallet_not_found` (not registered), `shielded_spend_unresolved`, `storage` | QT-101 |
| `set_load_on_startup(id, bool)` | async | dash-qt's settings.json `"wallet"` list, kept in dw-appdb. The host follows dash-qt: Create/Open/Restore add, Close removes. A new network session loads only listed wallets. With no list stored (first M2 start) it loads every wallet and stores nothing until the list is first set or a wallet is removed. A stored list that names no registered wallet (stale ids, an empty value, "none") also loads every wallet, and is stored again with every wallet on it. A change that would leave no registered wallet listed is refused, nothing changed. `remove_wallet` takes the removed wallet off the list in the transaction that deletes its app metadata, and lists the first open wallet in `wallet_infos` order when no other would be listed; removing the last wallet stores "nothing to load", with or without a list before, so the next wallet added is the only one listed. If that transaction fails after the wallet left the store, the list is stored on its own, and kept in memory even if that fails too; if the wallet could not be deleted from the store and was on the list (or no list was stored), it stays on it beside the newly listed wallet, in memory and, when that write succeeds, stored, so the next start loads both and the removal can be retried; a wallet that was off the list stays off it. A wallet registered while the list cannot be stored is listed in memory only when the list named no wallet, as the next start then opens every wallet; beside a listed wallet it shows unlisted, as stored (#113). | `wallet_not_found`, `last_startup_wallet` ("at least one wallet opens at start"), `storage` | QT-101 |
| `import_watch_only(xpub, WatchOnlyOptions{name, birth_height, lookahead})` | async | Registers a BIP44-account watch-only wallet with no vault record (interim for upstream U7, DESIGN-opus §2): the registration platform-wallet stores for any wallet (metadata, account xpub, address pools), then a load from wallet.sqlite. `watch_only = true`; sends fail with `send.watch_only`; `TxDraft.create_unsigned` works. The id is key-wallet's network-scoped digest of the account key (a seed wallet's id digests its root key), so importing the matching phrase later adds a second wallet instead of attaching keys. | `wallet.invalid_xpub`, `wallet.already_exists`, `wallet.name_rejected`, `invalid_argument` (lookahead), `storage` (the dispatch journal is unavailable, m4 §2.13) | QT-114, QT-077 |
| `account_xpub(id, account)` | async | `AccountXpub { account, derivation_path, xpub }` (`tpub` off mainnet). Public data: no grant. Watch-only wallets return their imported key. | `invalid_argument` (account not derived) | IOS-111 |

### 2.2 Transaction actions and exports (`tx_actions.rs`) — owner R1

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `tx_detail_extras(id, txid)` | async | `TxDetailExtras { is_coinbase, total_credit, total_debit, net, matures_in, in_mempool, abandoned, can_abandon, can_resend, dust_locked_outputs, last_announced_at }`. `in_mempool` is `None` unless a peer announced the tx since start: SPV sees no mempool (§6). | `history.tx_not_found` | QT-075, QT-091, QT-092, IOS-031 |
| `abandon_transaction(id, txid)` | async | dash-qt Abandon: allowed when not abandoned, unconfirmed, not InstantSend-locked and not coinbase (SPV cannot know mempool membership, so `InMempool` is never the refusal). Exception (#170 case 14): an InstantSend-locked transaction is abandoned when a transaction in a block of the SPV header chain, at or below the wallet's ChainLock whose block that chain holds, spends one of its inputs, nothing descending from it is in a block, locked or finalized, the history load was complete and the scan has passed the ChainLock with no replay pending; inputs a recorded block of that chain spends stay spent, only inputs the wallet holds unspent from a scanned block are released, and any other missing evidence refuses `InstantLocked`, or `RescanFirst` when all of that holds and the only inputs missing are held by the transaction's own spend claim restored at load (a restart and a rescan give that evidence). The transaction and its recorded descendants leave key-wallet and wallet.sqlite (persisted as a sweep that releases every input no processed block spent; under the exception, only the inputs the wallet holds unspent from a scanned block) and show as `Abandoned` (amount in brackets, kept in app.sqlite); their change leaves the balances. The coins they spent come back through a filter rescan from the coins' blocks, which rewinds the running SPV client, so the call needs SPV running and refuses first otherwise (`tx_action.spv_not_running`, review M2; nothing changes). After a wallet's own payment is durably abandoned, Desktop queues an SPV client rebuild to clear its rebroadcast timer. Inputs from abandoned or swept payments cannot be offered again until the old client stops, even if their rescan already completed. An in-flight send can delay stop, and the original payment may still confirm. A batch shares one rebuild, wallet data stays open, and an already stopped or replaced client needs no rebuild. A move or consolidation of mixed coins still reserves its inputs until the move or a competing spend is locked or confirmed. If it confirms later anyway, it shows as confirmed again. Emits `HistoryChanged`, `Balances`. | `tx_action.spv_not_running`, `sync.rescan_in_progress` (the scan that looks for the transaction is not done), `history.tx_not_found` (as `tx_action.tx_not_found`), `tx_action.refused{refusal}` | QT-091, IOS-034 |
| `resend_transaction(id, txid)` | async | dash-qt Resend: hands the stored tx to dash-spv again. Allowed when unconfirmed, not abandoned, not coinbase, not IS-locked and funded by the wallet. dash-spv sends a txid once per client run (its own timer rebroadcasts), so where the client that runs can have it already, the client runs anew first: one restart at a time, and after whatever else is being sent (at most 75 s, then `busy`). Returns once the tx is handed to a client that runs and has a peer, after a 2 s hand-off window. Three outcomes: handed over (`Ok`); not handed over (`no_peers` when there is no peer or dash-spv refused to send, `spv_not_running`, `busy`); and not known once the hand-off began (`send.broadcast_unknown`: the client stopped or lost its peers, or any other error). None of them changes the payment, except that a chunk (below) is no longer abandoned once its hand-off began. There is no verdict. Desktop's SQLite store does not stage unconfirmed outgoing transactions for replay on load. An abandoned, still-pending CoinJoin move or consolidation chunk also offers Activity Resend. Where the client that runs got the chunk already, it runs anew first, and the chunk stays abandoned until then. Resend then clears the saved abandon mark before handing off the original signed bytes. A chunk waits for the network's answer, and every failure of its hand-off, also a refused one, is `send.broadcast_unknown`: the app sends it again when it reconnects. Its reservation continues until network evidence resolves the chunk. | `tx_action.refused{refusal}`, `sync.rescan_in_progress` (as for Abandon), `tx_action.spv_not_running`, `tx_action.no_peers`, `send.route_refused` (`busy`), `send.broadcast_unknown` | QT-091 |
| `drop_unconfirmed(id?)` | async | iOS bulk "remove unconfirmed": abandons every unconfirmed tx of the wallet (or of all wallets) that `abandon_transaction` would, InstantSend-locked ones only under its ChainLock exception (releasing only inputs proven unspent), then schedules one rescan, from the earliest first-seen height of them all. Returns the count. | `tx_action.spv_not_running` (the rescan) | IOS-034, IOS-113 |
| `export_history_csv(id, filter, sort, unit, type_names, utc_offset_secs)` | async | dash-qt §4.7 bytes: columns `Confirmed`, `Watch-only` (watch-only wallets only), `Date` (`yyyy-MM-ddTHH:mm:ss` at `utc_offset_secs`), `Type`, `Label`, `Address`, `Amount (<unit name>)`, `ID`. Every field quoted, `"` doubled, `,` separators, `\n` line ends, signed amounts with no separators. `type_names` = 19 localized `TxType` strings in enum order; empty = dash-qt English. Golden vectors: `testdata/csv_export.json` (R1 adds them). | `history.invalid_query` (filter, or `type_names` count not 0 or 19) | QT-093 |
| `tx_notices(id, txids)` | async | `[TxNotice { txid, record_index, amount, timestamp, tx_type, address, label, coinjoin_internal }]` for a `NewTransactions` event: one per dash-qt record. Unknown txids are skipped. | — | QT-031…033, IOS-116 |

A payment that is out of its block stays in Activity as unconfirmed, in the open session as after a restart: one
that spends the wallet's coins, whoever made it, and one that pays it. Its coins stay spent for it. What it pays the
wallet is neither counted nor offered until a block has it, or a lock once the wallet has the payment again, also once
it was sent again. Desktop learns of it from dash-spv or from the synced headers, and that it is in its block again
too. `abandon_transaction` gives the coins back. Where a restart has to come first it answers
`RescanFirst`, and `can_abandon` stays true, so that the page can say so. It is false where nobody knows whether the
payment is locked. A signed payment that needs what a payment out of its block pays, or another payment of its coins,
is refused before it is sent: `send.prepared_tx_spent`, a PSBT with a `psbt.coin_*` code (§2.8). A shared masternode's
saved spend back is the exception: it may be sent again then.

When a fork removes a payment whose verified InstantSend lock this wallet learned during the session, Desktop
keeps its Activity record pending and locked. It excludes any inputs returned to the wallet from balances and
coin selection, and `abandon_transaction` applies the InstantSend refusal and its ChainLock exception. This
fallback lasts until the session ends. Desktop buffers up to 4,096 verified locks and 65,536 input references
per session, matching each lock when the wallet learns its transaction or an output it spends. After any
eviction or a lock too large for the buffer, a forked-out payment spending the wallet's own coins whose lock
status is unknown stays pending. Its inputs stay excluded for the session, and Abandon and Resend refuse it.
When a truncation returns a coin whose spender was never recorded, Desktop keeps it excluded for the session
if a verified lock names it or the buffer has overflowed, even before Desktop has processed the coin's
funding record. A detected truncation without an event can match the live wallet's unspent coins against
buffered verified locks in the same write that holds the inputs. A verified lock received after the event
or the detection that names a coin the event returned or the detection read keeps that coin excluded for
the session. After overflow, Desktop compares its last unspent-coin read with the post-fork read and holds
the restored inputs. When a pre-fork read is unavailable, the wallet shows its coins as unverified and
refuses spending with `rescanFirst`. A completed Rescan clears the inferred hold if it starts below the
detected height and covers the earliest known removed spend. With no spend evidence, Desktop uses the
wallet's birth for the rescan. For a recorded own spend that was removed before its lock verified, the
removed record stays in memory for the session. A subsequent verified lock restores the pending row and
excludes its inputs that are still unspent. Any verified lock also excludes, for the session, the unspent
inputs of the removed own spends it descends from through transactions the wallet knows; their rows stay
out of the history.

### 2.3 Fees and coin control (`fees.rs`) — owner R1

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `fee_policy()` | sync | `FeePolicy { source: Recommended, min_relay_per_kb: 1000, max_custom_per_kb: 10_000_000, max_tx_fee: 10_000_000, max_broadcast_rate_per_kb: 10_000_000, targets }` with dash-qt's targets 2/4/6/12/24/48/144/504/1008 (§6). | — (`SendError` domain) | QT-057, QT-058 |
| `coin_selection_summary(id, outpoints, payment, recipients, change_address, fee, all_change_to_fee)` | async | dash-qt panel values: `quantity, amount, bytes (148·in + 34·(out+1) + 10, −34 without change), fee, after_fee, change, change_to_fee, insufficient_funds, refusal, fee_tolerance_per_input, unavailable`. `recipients` are `SummaryRecipient { address?, amount, subtract_fee }`, as far as entered: a missing or unreadable address counts as P2PKH. Once an amount is entered, the size, the fee, the change and `insufficient_funds` are those of the payment's plan (`send/plan.rs`), not dash-qt's estimate: with too little left for a change output there is none and what is left is the fee, and a recipient that pays the fee needs no more than the amount. `refusal` says why the coins cannot pay when more of them would not help: `TooSmallAfterFee` (a recipient that pays the fee would get dust) or `TxTooLarge` (more than 500 coins). `unavailable` lists chosen coins that are spent or gone, for QT-074, and for a `payment` (Send always, its amounts entered or not; Tools never) those it refuses as `OutpointUnavailable` (locked, reserved, immature, or a CoinJoin account's); none of them is in a sum. Reads coins only. | `invalid_argument` (outpoint) | QT-072, QT-074 |

### 2.4 Tools window (`tools.rs`) — owner R1

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `node_info()` | sync | `NodeInfo { client_version, user_agent, data_dir, startup_time, network, connections_in, connections_out, local_addresses (empty), tip_height/time/hash, best_chainlock, masternodes, evonodes, mempool_tx_count: None, mempool_usage_bytes: None }`. MN counts come from the SML and are `None` before the masternode phase finishes. `tip_hash` and `best_chainlock.block_time` are `None` (dash-spv exposes neither through platform-wallet). The user agent is the one the SPV client now announces (`/dashwallet-desktop:<version>/`). | — | QT-143, IOS-107 |
| `warnings()` | sync | `[EngineWarning { code: PrereleaseBuild\|UncleanShutdown\|SyncStalled\|ClockSkew\|PlatformContextUnavailable, detail }]`, most severe first. Re-query on `Notice` and `Sync`. `UncleanShutdown`: the previous session left its open-session marker. `ClockSkew` is never sent: dash-spv does not expose peer time offsets. | — | QT-040 |
| `disconnect_peer(address)` | async | Drops one peer; dash-spv may dial a replacement. Needs the dash-spv network-manager accessors (upstream U2; `ban_peer`, `unban_peer` and `disconnect_peer` exist there). **`NotImplemented` until U2** (with `ban_peer`, `unban_peer`, `banned_peers`). | `sync.peer_not_found`, `sync.spv_not_running` | QT-147 |
| `ban_peer(address, duration_secs)` / `unban_peer(subnet)` / `banned_peers()` | async | Ban list persisted with the SPV data; `BannedPeer { subnet, banned_until }`. | `sync.peer_not_found`, `invalid_argument` | QT-147 |
| `rescan_progress()` | sync | `Option<RescanProgress { from_height, current_height, target_height, started_at }>`. | — | QT-117, IOS-113 |
| `cancel_rescan()` | async | `abortrescan`: stops at the current height and keeps what was found. `false` when none ran. | — | QT-117 |
| `reset_chain_data()` | async | QT-148 "Rebuild Index" equivalent: deletes `spv/`, as a whole or not at all, and keeps wallets, vault and app data. It is renamed aside first and deleted once the replays are stored; the next open or SPV start puts one set aside back and deletes what is left of one given up. An SPV client still ending is waited for: `wallet` if that takes too long or it failed, `io` while an earlier session's client still saves, with nothing changed. Needs SPV stopped. The next `start_spv` resyncs and rescans from each birth height. | `sync.spv_running` | QT-148 |
| *(in `start_spv`)* | – | **Empty places in the chain data** (`chain_gaps`). dash-spv takes an empty place among its stored block filters or block headers for a block without a payment, and chain data an older version stored can have some. The first start with this code looks through all files of `spv/filters/`, `spv/block_headers/` and `spv/filter_headers/`, before dash-spv opens them, and stores that it did (setting `chain_gaps.looked`). Every later start, and every restart of a running dash-spv, looks again only when a file is missing between the lowest and the highest of `spv/filters/`; the setting is cleared first. Only a place below a filled one counts; what is still to be fetched does not. The files of 0.x, without a checksum, are read too; one of a form the look does not know counts as whole, and the setting is not stored, so the next start looks again. A folder that is a link is followed, as by dash-spv; a file that is one, or no regular file, is not read and counts as empty. Each wallet scanned past one gets a replay record from just below it (or from its birth among the missing ones), a closed one too; then the open ones go back, and the filter files from there up are deleted, the highest first, after those without any filter: cut short, that leaves none of the gaps wider; with an empty place among either kind of header `spv/` goes as in `reset_chain_data`, and every wallet goes back 100 blocks at least, no further than its birth: without the stored headers dash-spv cannot tell a fork while the app was closed. Filters without any file in `spv/block_headers/`, left of a deletion cut short, go the same way at every start, whether or not one is missing among them: dash-spv could start the headers above them and pass over the blocks in between. Only the folders that were looked at are deleted from; another one at their place before or after that is an error. `Notice{BlocksMissed}` follows if an open wallet had been scanned past one, once SPV runs: until then the setting `chain_gaps.untold` keeps it for a later start. `stop_spv` or a close during the look ends it at the next file, with nothing changed. An error leaves SPV stopped (`SpvError`); one storing the setting only makes the next start look again. |
| `history_gap()` | async | `Option<HistoryGap { start_height, wallets }>`: the open wallets whose scan start (their birth, raised to the network's HD floor) is below the first block header stored under `spv/`. dash-spv anchors its headers once, while its storage is empty, and never scans a filter below that anchor, so those wallets miss their earlier payments until `reset_chain_data`. `None` when no header is stored or every open wallet is covered. Reads dash-spv's header files; works with SPV running or stopped (a fresh anchor reaches disk within about 5 s of the start). A wallet closed during `reset_chain_data` and not open at the next start is reported once opened, though its history was scanned under the old anchor; another reset clears it. | — | #172 |
| `set_birth_height(id, height)` | async | Stores a new birth height. If it is lower than the old one, a rescan from it is scheduled. | `sync.height_out_of_range` | IOS-113 |

Changed M1 behaviour: `rescan` returns `sync.rescan_in_progress` while a rescan runs ("Wallet is currently
rescanning"); `peers()` fills more `PeerInfo` fields once U2 lands (until then only addresses, as in M1). A
rescan from below a wallet's birth height lowers (and stores) the birth height to the rescan start, because
dash-spv never scans below it; dash-qt's `rescanblockchain` scans from any height. The height checks of `rescan`
and `set_birth_height` use the best known height (SPV tip or the wallets' processed heights); with none known,
`rescan` refuses any height above 0 (as in M1) and `set_birth_height` skips the check.

### 2.5 Console (`console.rs`) — owner R1 (`dw-console`)

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `console_commands()` | sync, free | `[ConsoleCommand { name, category, sensitive, available }]` sorted by name: about 80 Core names (DESIGN-opus §1.14) plus `help`, `help-console`. Unknown or unavailable ones answer `console.not_available`. In M2, 31 are available: wallet info/balances/addresses/labels, `listunspent`/`lockunspent`/`listlockunspent`, `listtransactions`/`gettransaction`, `sendtoaddress`, `signmessage`/`verifymessage`/`validateaddress`, `abandontransaction`, `rescanblockchain` (no stop height)/`abortrescan`, `listwallets`/`loadwallet`/`unloadwallet`, `walletpassphrase`/`walletlock`, `getblockcount`, `getbestchainlock`, `getconnectioncount`, `getpeerinfo`, `getnetworkinfo`, `uptime`, `help`, `help-console`. Results carry only fields an SPV wallet knows. | — | QT-145 |
| `console_redact(line)` | sync, free | dash-qt history redaction: the arguments of `importprivkey`, `importmulti`, `sethdseed`, `signmessagewithprivkey`, `signrawtransactionwithkey`, `upgradetohd`, `walletpassphrase`, `walletpassphrasechange` and `encryptwallet` become `(…)`. The host echoes and stores only this text. `line` is bytes and is zeroized. | `console.parse_error` | QT-145 |
| `NetworkSession.console_execute(wallet_id?, line, grant_id?)` | async | dash-qt grammar: whitespace or comma separators, quotes, nested calls, `[key]`/`[0]` indexing. Runs on engine calls with Core names and result shapes. `ConsoleOutput { text, is_json }` (JSON with 2-space indent). Commands that spend, sign or reveal first fail with `console.authorization_required{purpose, wallet_id}`; the host authorizes and repeats the line with the grant. `walletpassphrase` maps to `Vault.unlock` plus Core's relock timer (`NetworkSession.relock_after`: one per session, replaced by a later `walletpassphrase`, cancelled by `walletlock`/`lock_vault` and session close, holding no strong reference to the session; review L1), `walletlock` to `Vault.lock`. M3 adds the governance, masternode and CoinJoin commands. | `console.parse_error`, `console.rpc_error{code, message}` ("message (code N)"), `console.not_available{command}`, `console.authorization_required`, `console.wallet_required` | QT-145 |

Console output is RPC data in Core's English, as dashd prints it. It is the one Rust-produced text the host
shows as is. Error copy still comes from the code.

### 2.6 Compatibility import/export (`compat.rs`) — owner R2

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `Engine.inspect_wallet_file(path)` | async | `WalletFileKind`: `DumpWallet{network, has_mnemonic, has_hd_seed, has_xprv, loose_key_count, script_count, label_count}`, `WalletDatSqlite{encrypted, has_mnemonic}`, `WalletDatBdb{encrypted}`, `DwBackup{network, wallet_count, created_at, format_version}`, `Psbt`, `Unknown`. Detects by content and decrypts nothing. | `compat.file_unreadable` | QT-106, QT-107, QT-110 |
| `import_dump_wallet(path, ImportOptions)` | async | Rebuilds HD from the header: mnemonic + passphrase (Core quirks), else HD seed, else xprv. Account 0's addresses up to the last one outside the keypool are covered as `import_wallet_dat` does; another account is `compat.extra_hd_account` and an index past 100,000 `compat.wallet_too_large`. Labels go to the address book. Loose WIF keys and scripts are counted in the report, not imported (sweep is M5). Vault seed-safety order as `import_wallet`. `ImportReport { wallet_id, labels_imported, labels_not_imported, keys_not_imported, scripts_not_imported, p2pk_omission, core_compat_seed }`. An xprv-only header or a 16..63-byte HD seed returns `compat.unsupported_hd_material`; a seed outside 16..64 bytes is `compat.corrupt`. | `compat.unsupported_format`, `compat.corrupt`, `compat.no_hd_chain`, `compat.unsupported_hd_material`, `compat.network_mismatch`, `compat.already_exists`, `compat.no_vault`, `compat.vault_locked`, `storage` (the dispatch journal is unavailable, m4 §2.13) | QT-107 |
| `import_wallet_dat(path, wallet_passphrase?, ImportOptions)` | async | SQLite descriptor wallet.dat and legacy Berkeley DB. Reads the records, decrypts `mkey` / `ckey` / `chdchain` with the passphrase, and restores the mnemonic or a 64-byte HD seed. A legacy wallet's network comes from its HD public keys; account 0's receive and change ranges (a descriptor wallet's `next_index` of each) are derived past the gap and applied again at every load; another account is `compat.extra_hd_account` and a chain with more than 100,000 keys `compat.wallet_too_large` (both also from `inspect_wallet_file`); more than 100,000 standalone (non-HD) keys is `compat.too_many_plain_keys`; more than 10,000 coin locks is `compat.unsupported_format`; a file Dash Core has not finished writing (a legacy wallet with a page whose log number is not reset, a SQLite one with a non-empty `-wal` or `-journal` beside it or longer than its header says) is `compat.not_flushed`; a SQLite file that fails `PRAGMA integrity_check`, as Dash Core checks it at every start, is `compat.corrupt`; a blank or watch-only descriptor wallet is `compat.no_private_keys`; address-book entries beyond 50,000 are skipped and counted in `labels_not_imported` (not refused). Persistent coin locks (`lockedutxo`) become manual locks and the CoinJoin salt is kept; the range, locks and salt are written in one transaction before the wallet is registered or, when the file's seed attaches keys to a watch-only wallet, before the seed is stored in the vault, so no send treats the wallet as having keys before its locks exist. The range is applied before `WalletCreated`; if it cannot be, the import fails and a newly registered wallet is taken out again with its rows. A failed import leaves none of Core's rows, with these exceptions: a seed the vault already held for a wallet that is neither registered nor closed keeps its rows, Core's included; a rollback step that itself fails is logged and can leave them; and a watch-only wallet keeps, for that session, the wider range already applied in memory (its own addresses; the setting is not stored). A file whose wallet is already there with its keys, open or closed, fails with `compat.already_exists` and changes nothing of it. `restore_backup` applies a bundled range the same way, before the restored wallet is announced. Loose keys and scripts are counted, not imported; in a descriptor wallet those are the single-key and the other descriptors outside the master key's receive, change and CoinJoin chains, as an imported key, a multisig or `migratewallet` of a non-HD wallet leaves them. A valid Core HD form that this store cannot restore is `compat.unsupported_hd_material`, with advice to move funds from Dash Core. | as above + `compat.too_many_plain_keys`, `compat.passphrase_required`, `compat.wrong_passphrase`, `compat.no_private_keys`, `compat.unsupported_hd_material`, `storage` (the dispatch journal is unavailable, m4 §2.13) | QT-106 |
| `import_key_material(KeyMaterial, ImportOptions)` | async | `HdSeed{seed}` (16..=64 bytes) or `Descriptors{json}` (`listdescriptors true`, BIP44 account 0 of one master key; `next_index` of each chain is covered as `import_wallet_dat` does, one over 100,000 is `compat.wallet_too_large`, and other chains of the key count in `keys_not_imported}`). A valid master xprv or descriptor without a recovery phrase that this seed-only store cannot restore returns `compat.unsupported_hd_material`; the desktop has no xprv choice. The result has `has_mnemonic = false`. Bytes are zeroized. | `compat.invalid_key_material`, `compat.unsupported_hd_material`, `compat.network_mismatch`, `compat.already_exists`, `compat.no_vault`, `compat.vault_locked`, `storage` (the dispatch journal is unavailable, m4 §2.13) | QT-108 |
| `export_for_core(id, CoreExportFormat, dest_path, grant_id)` | async | `DumpWallet` (Core's format byte for byte) or `ImportDescriptorsJson`. Rust writes the file, mode 0600, and never replaces an existing file; the file gets its name only once written and synced, as a backup does ([`dwbackup-v1.md`](dwbackup-v1.md) §4). Needs a `RevealSecret` grant for the wallet, redeemed after the checks. `ExportReport { path, format, key_count, warnings }`. | `compat.grant_invalid`, `compat.watch_only`, `compat.destination_unwritable`, `compat.vault_locked` | QT-109 |
| `core_mnemonic_compatibility(id)` | async | `{ core_compatible, warnings }`: whether "phrase + passphrase + `upgradetohd`" rebuilds this wallet in dash-qt (English phrase that passes Core's check). The phrase itself comes from `Vault.reveal_mnemonic`. | `compat.watch_only` | QT-109 |

A `wallet.dat` import reports P2PK omissions from the source wallet’s own transaction records. The report is
shown at import and does not change the balance or persist in the restored wallet. Confirmed outputs can be
reported before mining maturity. Pending receipts or spends and unreadable transaction records leave the amount
unknown when the file shows an otherwise unspent P2PK output. Coins absent from the file or received after it was
saved are outside the report.

Warnings: `MnemonicNotCoreCompatible`, `CoinJoinAccountNotScannedByLegacyCore` (the DIP9 account; DESIGN.md R2).
Release-blocking checks are DESIGN-opus §4.3 `restore` and §4.4 items 1–3, in `regtest/` (R2).

**Status (R2): works.** Notes on what the implementation does beyond the table:

- Every Core import derives a phrase with Core's BIP39 rules and checks the seed against the file's
  master key (dumpwallet header xprv, wallet.dat descriptor key, listdescriptors key) before
  storing it. Birth height defaults to 0. The lookahead is Core's 1000, which is also key-wallet's
  `MAX_LOOKAHEAD`; the addresses the file says were handed out on each chain are covered on top of it.
  Both are stored with the wallet and applied again whenever the session opens.
- A valid HD form this seed-only store cannot restore returns `compat.unsupported_hd_material`:
  `import_wallet_dat.xprv` / `import_dump_wallet.xprv` /
  `import_key_material.xprv` (a master key without its seed or phrase) and
  `import_dump_wallet.seed_length` for a decoded seed of 16..63 bytes. A dump seed outside
  16..64 bytes is damaged input and returns `compat.corrupt`. A 64-byte HD seed becomes a wallet
  with `has_mnemonic = false` (vault records `SeedDerivation::RawSeed`).
- `import_*` maps "the wallet exists with keys" to `compat.already_exists` and a phrase no BIP39
  rule accepts to `compat.corrupt`. Labels the wallet cannot hold (addresses outside its derived
  range) are skipped and not counted.
- `export_for_core(DumpWallet)` writes Core's layout (`dw-compat::dump::write`) with every derived
  BIP44 account 0 key, `label=` for address-book entries, `change=1` on the change chain and
  `reserve=1` for unused receive keys; key times are `1970-01-01T00:00:01Z` (Core's "no metadata",
  so `importwallet` rescans from genesis) and the best-block hash is written as `unknown` (the
  engine stores no block hashes). `ImportDescriptorsJson` writes the receive and change chains
  (active, range ≥ 1000, `next_index` = used count) and the CoinJoin chain (inactive), timestamp 0.
- `core_mnemonic_compatibility` needs the data key (unlocked or unencrypted vault) and compares
  Core's seed of the stored phrase with the stored seed.

### 2.7 Backups (`backup.rs`) — owner R2

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `backup_wallet(id, dest_path, backup_passphrase?)` | async | Writes a `.dwbackup` (the wallet's secrets and app.sqlite rows sealed under a fresh per-backup key, a slot wrapping only that key — never the vault's data key — built in memory; nothing of other wallets). Encrypted vault: uses the vault passphrase slot, needs the vault unlocked, `backup_passphrase` must be `None`. Unencrypted vault: `backup_passphrase` is required. Replaces no file; the file gets its name only once written and synced ([`dwbackup-v1.md`](dwbackup-v1.md) §4). `BackupInfo { path, wallet_id, created_at, size_bytes, automatic }`. | `backup.vault_locked`, `backup.passphrase_required`, `backup.destination_unwritable`, `invalid_argument` | QT-110 |
| `restore_backup(path, passphrase?)` | async | Verifies the MAC, re-encrypts the records under this vault's key (vault unlocked) and registers the wallets in seed-safety order. Returns their ids. A backup this vault wrote opens without a passphrase only on an unencrypted vault; on an encrypted one it needs the vault passphrase, the current one or the one it was made under (review DW-E0-03 r3; m1-engine §2.2 "Backup bundles"). Then a wrong passphrase counts toward the vault's throttle, so `vault.throttled` can follow. A failure after a wallet was registered removes every wallet the call registered (all or nothing). | `backup.wrong_passphrase`, `backup.corrupt`, `backup.unsupported_version`, `backup.network_mismatch`, `backup.already_exists`, `backup.vault_locked`, `storage` (the dispatch journal is unavailable, m4 §2.13; before any bundle is opened) | QT-110 |
| `backups()` | async | Every complete backup directly in the network's backup folder, newest first, no links: automatic ones and those of `backup_wallet`, told apart by `automatic`. Rotation counts and deletes only the automatic ones. | `EngineError` | QT-110, QT-116 |
| `automatic_backups(id?)` | async | Complete backups only, newest first. Format: [`dwbackup-v1.md`](dwbackup-v1.md). The engine writes `backups/<wallet>.YYYY-MM-DD-HH-MM.dwbackup` (`-2` to `-99` after the minute for more of one minute) when a wallet is added, for every wallet once per session (at open, or for an encrypted vault locked then, after its first unlock), again after a credential change (encrypt, recover, passphrase change), and for a wallet whose last one failed when a user backup succeeds; only while the data key is available (vault unlocked or unencrypted), and none for a vault only this device opens (`set_device_bound`). It keeps the newest `keep`, sends `Backups` when it writes one and `Notice{BackupFailed}` on failure ([`dwbackup-v1.md`](dwbackup-v1.md) §4). CoinJoin is not gated on backups (dash-qt quirk #10). | — | QT-116 |
| `automatic_backup_failures()` | async | `[(wallet id, failed_at)]`: the wallets whose latest automatic backup failed, and when (UNIX seconds), kept across restarts until an automatic backup of the wallet succeeds (a user backup that succeeds runs one), `keep` is set to 0 or the wallet is removed ([`dwbackup-v1.md`](dwbackup-v1.md) §4). | — | QT-116 |
| `backup_policy()` / `set_backup_policy(keep)` | sync / async | `BackupPolicy { keep (0..=10, default 10), directory }`. Deletes no backup: each wallet's next automatic backup deletes its oldest beyond `keep`, and `keep` 0 writes none. `keep` 0 also forgets the recorded failures. Waits for an automatic backup being written. | `invalid_argument` | QT-116 |

**Status (R2): works**, format [`dwbackup-v1.md`](dwbackup-v1.md). An encrypted vault's backups
open with the vault passphrase of backup time; an unencrypted vault's user backups need a backup
passphrase; its automatic backups open only in the vault that wrote them (no passphrase to wrap
with). `restore_backup` registers the wallet from its seed and restores its app.sqlite rows; wallet
state comes from the rescan. A backup holds one wallet's data only (no wallet.sqlite snapshot since
review M4; older files carry one, which is ignored). Each bundle has its own key, so a backup's
passphrase opens that backup and nothing else (review H2).
Watch-only wallets: `NotImplemented{call: "backup_wallet.watch_only"}`.

### 2.8 PSBT (`psbt.rs`) — owner R2 (`dw-psbt`)

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `TxDraft.create_unsigned()` | async | dash-qt "Create Unsigned": plans as `estimate` does and returns a PSBT with UTXO and derivation data (derivations for the wallet's funds addresses only: none for a contact's, MG-05 D19, or a keys-only account's, MG-04 D55). Signs and reserves nothing, needs no grant, works for watch-only wallets. The host copies `to_base64()` to the clipboard and offers Save (`to_bytes()`). | `SendError` codes of `estimate` | QT-076, QT-077 |
| `parse_psbt(data)` | sync, free | Binary or base64, at most 100 MiB. **Works now** for the size check. | `psbt.too_large`, `psbt.invalid` | QT-078 |
| `Psbt.to_base64()` / `to_bytes()` / `unsigned_txid()` | sync | Encodings. | — | QT-077…079 |
| `NetworkSession.analyze_psbt(wallet_id?, psbt)` | async | `PsbtAnalysis { outputs[{address, amount, is_mine}], fee, total, unsigned_inputs, status: MissingInputInfo\|NeedsSignatures\|Complete, signability: NoWallet\|WatchOnly\|NoMatchingKeys\|CanSign, external_sent, unsigned_txid }` (dash-qt's dialog lines). `unsigned_txid` = the unsigned transaction's txid, which signatures and other PSBT fields leave unchanged: it names the payment for the desktop's once-per-session broadcast guard (dw-app `unsignedTxid`, U-05 D40); dw-ffi's `PsbtAnalysis` does not carry it yet. Amounts come only from an input's `non_witness_utxo` whose txid is the input's (`witness_utxo` is ignored: Dash has no segwit and the legacy sighash does not commit to the amount); `fee` and `total` are `null` while any input lacks one. `total` = what leaves the wallet: its inputs − the outputs paying it (= external outputs + fee when every input is the wallet's; every output + fee without a wallet). `external_sent` = outputs to scripts the wallet does not own, fee excluded. An output to an address of one of the wallet's keys-only accounts (a masternode provider key's, an identity or asset-lock key's) is not the wallet's here (`is_mine` false, counted in `total` and `external_sent`): the wallet tracks no coin there (MG-04 D55). | `psbt.network_mismatch` | QT-079 |
| `sign_psbt(id, psbt, grant_id)` | async | Signs the wallet's inputs through `VaultSigner` and returns a new `Psbt`. An input paying one of the wallet's masternode owner or voting keys is not the wallet's to sign: left unsigned, and `analyze_psbt` doesn't count it signable (MG-04 D50). Refuses, before the grant is redeemed, a PSBT whose fee is unknown (an input without a txid-verified `non_witness_utxo`: `psbt.fee_unknown`) or above 0.1 DASH (`MAX_TX_FEE`, as `send.absurd_fee`: `psbt.absurd_fee{fee}`); a signed PSBT can be broadcast anywhere, so `broadcast_psbt`'s rate check is no bound. Needs a `Payment{max_duffs, payment}` grant for the wallet, issued for this transaction (its unsigned txid), with `max_duffs ≥ total` (the wallet's net outflow, fee included; review H1), redeemed after the checks. A quick-unlock grant is therefore bounded by its spending limit fee included, as in Send, where `TxDraft.prepare` caps `total_debit` (fee included) the same way (fix-review L4; m1-engine.md §2.7.1): one limit, one meaning. The `psbt.absurd_fee` check looks at the whole transaction's fee, including the share other parties' inputs pay, so a multi-party PSBT whose total fee is above 0.1 DASH is refused even when this wallet's share is small (conservative by choice). | `psbt.watch_only`, `psbt.vault_locked`, `psbt.grant_invalid`, `psbt.fee_unknown`, `psbt.absurd_fee{fee}`, `psbt.coin_held`, `psbt.grant_exceeded{max_duffs}` | QT-079, IOS-016 |
| `broadcast_psbt(psbt)` | async | Finalizes, refuses rates above 0.1 DASH/kB (fee from verified input values only; an input without one is `psbt.invalid`) and broadcasts with `TxDraft.broadcast`'s verdict rules (m1-engine.md §2.7.1). Returns the txid. | `psbt.not_complete`, `psbt.fee_rate_too_high`, `psbt.coin_held` (the wallet holds a coin of it), `psbt.coin_spent{outpoint}` (another transaction spends a coin of it, in a block of the current headers or with an InstantSend lock, as far as the wallet knows: where its store can't say which coins blocks spent, the history alone decides, and the network refuses the rest), `psbt.coin_in_use{outpoint}` (a payment neither confirmed nor abandoned spends a coin of it; abandoning that one frees it), `psbt.coin_in_use_no_abandon{outpoint}` (the same where `can_abandon` is false for that payment, or Activity does not list it), each before anything is sent or marked as sent, `psbt.no_peers`, `psbt.broadcast_rejected{reason}`, `psbt.broadcast_unknown{reason}`, `send.held_until_restart` (a rejection whose fresh sent mark could not be dropped: not sent, its inputs held from the next start, where it is listed pending, to be abandoned) | QT-079 |

#**Status (R2): works.** dw-psbt implements Dash Core's PSBT subset (BIP174 v0, legacy inputs with
`non_witness_utxo`; P2PKH signing and finalizing; other scripts carried, not signed). Signatures are
low-R like Core's `CKey::Sign` (the vault signer grinds), so signing dashd's PSBT gives
`walletprocesspsbt`'s exact signatures. `create_unsigned` adds BIP32 derivations when the wallet's
master fingerprint is known (stored at import for wallets added from M2 on). `psbt.network_mismatch`
is not produced: a PSBT carries no network marker the engine can check honestly.

### 2.9 Vault additions Vault additions (`vault_m2.rs`, `vault.rs`) — owner S1

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `Vault.enroll_quick_unlock(grant_id)` (M1 signature) | async | Adds slot B and returns the wrap key, which the host stores in the OS biometric store (macOS: keychain item with `.biometryCurrentSet`). `ChangeCredential` grant issued with the passphrase. Linux: `vault.quick_unlock_unavailable`. | `vault.quick_unlock_unavailable`, `vault.grant_invalid`, `vault.not_encrypted` | IOS-011 |
| `Vault.authorize(…, QuickUnlock{wrap_key})` (M1) | async | Now accepted: issues `Payment` and `Spend` grants up to the spending limit (a `Spend` cap is the wallet's outflow, fee included, in both `TxDraft.prepare` and `sign_psbt`) and `SignMessage` grants. Refuses `RevealSecret`, `ChangeCredential` and `Wipe` (`vault.credential_required`), any spend above the limit (`vault.quick_unlock_limit_exceeded{limit_duffs}`), and any request once the passphrase is older than `passphrase_max_age_secs` (`vault.passphrase_stale`). `Vault.unlock` with quick unlock is a host flow: authorize first, then unlock with the passphrase only when needed. | as listed | IOS-011, IOS-016 |
| `Vault.quick_unlock_policy()` | sync | `QuickUnlockPolicy { enrolled, spend_limit_duffs (default 50_000_000), passphrase_max_age_secs (604_800), last_passphrase_at }`. | — | IOS-016 |
| `Vault.set_quick_unlock_spend_limit(grant_id, duffs)` | async | One of 0, 10_000_000, 50_000_000, 100_000_000, 500_000_000. `ChangeCredential` grant. | `invalid_argument`, `vault.grant_invalid` | IOS-016 |
| `Vault.recover_with_mnemonic(wallet_id, mnemonic, bip39_passphrase, new_passphrase)` | async | Forgot passphrase (DESIGN-opus §1.8). Checks that the phrase derives `wallet_id` and that the vault holds a seed for it, then replaces the vault with a new one encrypted with `new_passphrase` and holding that phrase. The throttle resets and slot B is removed. Other wallets' secrets are dropped and listed in `wallets_without_secrets` (they become watch-only until their phrases are imported), except those of accounts added to the wallet (docs/design/ACCOUNTS.md §7). When the vault holds the seed of any wallet that derives from the phrase, which of them were added as accounts is read from the app database; if that fails, the call is refused (`AccountsUnread`, code `storage` with data `vaultUnchanged`) and nothing is replaced. So it also is when that wallet was added by its own words and is no account. | `vault.recovery_mismatch`, `vault.passphrase_rejected`, `wallet_not_found`, `storage` | IOS-014 |
| `Vault.destroy(credential)` | async | Deletes the vault files, the OS-store key and the quick-unlock item once no registered wallet has secrets (`vault.not_empty`). This is the last step of "Delete All" / wipe, after `remove_wallet` for each wallet. Credential rule: the `Wipe` row of m1-engine.md §2.2. Returns the `NoVault` status. | `vault.not_empty`, `vault.credential_required`, `vault.wrong_passphrase`, `vault.throttled` | IOS-009, IOS-109 |

### 2.10 Desktop OS services (`desktop.rs`, crate `dw-desktop`) — owner S1

The surface is the same on every OS, so the bindings do not depend on the build host. On macOS the Swift
implementations in `PlatformServicesMac` serve the same protocols, and these calls return `desktop.unsupported`
unless noted.

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `acquire_single_instance(key, InstanceObserver)` | sync, free | `Some(InstanceGuard)` = primary; it delivers later launches' args to `on_forwarded`. `None` = another instance holds `key` (`DashWallet-<network>`): call `forward_to_primary(key, args)` and exit 0. Windows: named pipe; macOS and Linux: a path Unix socket `<key>.sock` in a 0700 directory whose owner is checked (`instance/unix.rs`, §8), not an abstract socket. | `desktop.os_error` | QT-001 |
| `forward_to_primary(key, args)` | sync, free | `false` when no primary listens. | `desktop.os_error` | QT-001 |
| `register_uri_schemes(app_id, exec_path, schemes)` | sync, free | Per-user registration for the Linux tarball and unpackaged Windows builds. Packages register at install time. | `desktop.os_error` | QT-150, IOS-048 |
| `autostart_enabled(app_id)` / `set_autostart(AutostartEntry, enabled)` | sync, free | Windows Startup shortcut; Linux XDG autostart (Flatpak: Background portal), launched with `--min --network=<net>`. macOS: hidden (dash-qt). | `desktop.unsupported`, `desktop.os_error` | QT-009 |
| `TrayIcon(TraySpec, TrayObserver)`, `set_tooltip`, `set_items`, `set_visible` | object | Windows `Shell_NotifyIcon` thread; Linux StatusNotifierItem (`ksni`). `desktop.unsupported` when the session has no tray host (GNOME without AppIndicator, disclosed in Options). | `desktop.unsupported` | QT-028…030, IOS-117 |
| `DesktopNotifier(app_id, NotificationObserver)`, `notify(DesktopNotification)` | object | WinRT toast / D-Bus `org.freedesktop.Notifications` / Flatpak portal; clicks come back with `deep_link`. | `desktop.unsupported`, `desktop.os_error` | QT-031, IOS-116 |
| `set_window_capture_excluded(hwnd, excluded)` | sync, free | Windows `WDA_EXCLUDEFROMCAPTURE`; returns whether it took effect. Linux: `desktop.unsupported` (the host shows a warning banner). | `desktop.unsupported` | IOS-006 |
| `decode_qr_codes(image)` | sync, free | Every QR code in a PNG/JPEG/BMP (file or clipboard), in reading order. Pure Rust; used on all OSes. | `desktop.no_qr_code`, `desktop.image_unreadable` | IOS-043 |
| `desktop_quick_unlock_provider()` | sync, free | `TouchId` / `WindowsHello` / `Unavailable`. **Works**: returns `Unavailable` until Windows Hello (M6). Touch ID is Swift's. | — | IOS-011 |
| `windows_hello_wrap_key(challenge)` | sync, free | Windows Hello signature over the vault challenge → HKDF wrap key. **M6**: `NotImplemented`. | — | IOS-011 |
| `Engine.export_logs(dest_path, extra_files)` | async | Zips the Rust logs of every network plus the Swift log files into `dest_path`. `LogExport { path, file_count, size_bytes }`. | `desktop.os_error` | IOS-112 |

## 3. Events (additions to `EngineEvent`)

| Event | When | Host reaction | Emitter |
|---|---|---|---|
| `NewTransactions { network, wallet_id, txids, catch_up }` | Transactions seen for the first time, batched over 100 ms (dash-qt). Never for status changes, and never for what a wallet's scan finds in an older block (not live) before that scan has reached the tip: a restore, a rescan or the catch-up after a start finds history, not news (#1668). `catch_up` = SPV not caught up (dash-qt shows nothing during initial sync; iOS sends one catch-up summary). | `tx_notices` → notifier: ≥ 100 rows in a batch become one summary ("Received and sent multiple transactions"); CoinJoin-internal rows are hidden unless "show CoinJoin popups" is on | R1 |
| `WalletLoadChanged { network, wallet_id, loaded }` | `load_wallet` / `unload_wallet` | reload wallet list and load states | R1 |

DashKit maps both. They are lifecycle events (queued, never dropped) because notifications cannot be
re-queried. `Notice{BackupFailed}` is now sent (§2.7).

## 4. Error codes

Common codes are unchanged (m1-engine.md §4). `DesktopError` has only `invalid_argument`, `not_implemented`
and `internal` of them. Domain codes (a dw-ffi test compares these rows with the enums):

| Domain enum | Codes |
|---|---|
| `TxActionError` | `tx_action.tx_not_found`, `tx_action.refused`, `tx_action.spv_not_running`, `tx_action.no_peers` |
| `ConsoleError` | `console.parse_error`, `console.rpc_error`, `console.not_available`, `console.authorization_required`, `console.wallet_required` |
| `CompatError` | `compat.file_unreadable`, `compat.unsupported_format`, `compat.corrupt`, `compat.passphrase_required`, `compat.wrong_passphrase`, `compat.no_hd_chain`, `compat.no_private_keys`, `compat.unsupported_hd_material`, `compat.network_mismatch`, `compat.invalid_key_material`, `compat.already_exists`, `compat.no_vault`, `compat.vault_locked`, `compat.grant_invalid`, `compat.watch_only`, `compat.destination_unwritable` |
| `BackupError` | `backup.vault_locked`, `backup.passphrase_required`, `backup.wrong_passphrase`, `backup.corrupt`, `backup.unsupported_version`, `backup.network_mismatch`, `backup.already_exists`, `backup.destination_unwritable` |
| `PsbtError` | `psbt.invalid`, `psbt.coin_held`, `psbt.coin_spent`, `psbt.coin_in_use`, `psbt.coin_in_use_no_abandon`, `psbt.too_large`, `psbt.network_mismatch`, `psbt.not_complete`, `psbt.fee_rate_too_high`, `psbt.fee_unknown`, `psbt.absurd_fee`, `psbt.watch_only`, `psbt.vault_locked`, `psbt.grant_invalid`, `psbt.grant_exceeded`, `psbt.no_peers`, `psbt.broadcast_rejected`, `psbt.broadcast_unknown` |
| `DesktopError` | `desktop.unsupported`, `desktop.os_error`, `desktop.no_qr_code`, `desktop.image_unreadable` |
| `VaultError` (M2 additions) | `vault.quick_unlock_limit_exceeded`, `vault.passphrase_stale`, `vault.not_empty`, `vault.recovery_mismatch` |
| `WalletError` (M2 additions) | `wallet.invalid_xpub` |
| `SyncError` (M2 additions) | `sync.spv_running`, `sync.rescan_in_progress`, `sync.peer_not_found` |

Calls in `fees.rs` use `SendError` (`fee_policy`) and `CoinsError` (`coin_selection_summary`). `tx_detail_extras`,
`export_history_csv` and `tx_notices` use `HistoryError`. `TxDraft.create_unsigned` uses `SendError`. None of
them adds a code. Parameters that the UI shows (review M-5 rule): `limit_duffs`, `max_duffs`, `size_bytes`,
`duffs_per_kb`, `version`, and `code` of `console.rpc_error`. DashKit forwards them in `ServiceError.parameters`.

## 5. Changes to M1 behaviour

- **History (R1).** `history_page` produces the remaining dash-qt types and statuses: `Abandoned` (from
  `abandon_transaction`), `Conflicted`, `CoinJoinSend` (the send flow's `DS=1` mark), `DustReceive` (dust
  protection) and the CoinJoin internal types. `TxRecord.involves_watch_only` is true for every record of a
  watch-only wallet. Balances of watch-only wallets are computed like any other's: the host shows them in
  dash-qt's watch-only column (QT-035). dash-qt mixes spendable and watch-only scripts in one wallet; we do not,
  so the two columns never both have values.
- **Wallet registry (R1).** `wallet_infos` lists loaded wallets only (§2.1). `import_wallet` of a seed whose
  wallet id is already registered without vault keys (for example a wallet `recover_with_mnemonic` left
  without its seed) attaches the keys and emits `WalletCreated` (M1 already reserved this path). An
  account-xpub watch-only wallet from `import_watch_only` never has a seed wallet's id (its id digests the
  account key, §2.1), so importing the matching phrase adds a second wallet; nothing attaches to it.
- **Rescan (R1).** `rescan` returns `sync.rescan_in_progress` while a rescan runs.
- **Vault (S1).** `VaultCredential::QuickUnlock` is accepted (§2.9); `enroll_quick_unlock` stops returning
  `NotImplemented` on macOS.
- **Notices.** `BackupFailed` is sent by the backup rotation (R2).
- **Import lookahead (R2).** `ImportOptions.lookahead` (default 1000, for every import) is
  stored with the wallet and applied again when a session opens; M1 kept it in memory only.
- **Vault signatures (R2).** `VaultSigner` signs low-R (Core's `CKey::Sign`).

## 6. Full-node-only features (DESIGN-opus §1.14)

| Feature | M2 answer |
|---|---|
| Fee estimation | `fee_policy().source = Recommended`: every target is 100,000 duff/kB (100 duffs a byte, as the official mobile apps pay: nodes with a full mempool drop a payment at the relay minimum without a word). The host keeps dash-qt's target list. `NodeEstimate` waits for the dashd RPC data source (post-M2). |
| Mempool size, InstantSend counters, credit pool, quorum health (Information tab) | `None` in `NodeInfo`. The host shows "—" with "Requires full-node data source". |
| "Not in memory pool" (abandon) | `in_mempool` is `None`; abandon is allowed without proof and the host warns that the transaction may still confirm. |
| Rebuild index | `reset_chain_data`. |
| Prune, dbcache, par, RPC server, UPnP/NAT-PMP, listen | Not offered. The Options dialog shows a "Not applicable to this wallet (SPV)" footnote. |
| Proxy / Tor | Shown, disabled with "requires engine update" until U1 (M6). The numeric-IP validation is still V1's. |
| Network traffic graph | M6 (U2). |
| Console commands without an engine equivalent | `console.not_available` ("Not available in SPV mode."). |

## 7. Open points routed to owners

- **R1**: the peer ban/disconnect calls need dash-spv's network-manager accessors exposed through
  platform-wallet's `SpvRuntime` (U2, small). Until then they stay `NotImplemented`; `peers()` keeps M1 behaviour.
- **R1**: the watch-only wallet needs a key-wallet account built from an xpub. If platform-wallet cannot register
  one without a seed, fall back to U7 and keep `import_watch_only` `NotImplemented`. The vault must not hold a
  fake seed.
- **R2** (resolved): `.dwbackup` format version 1 is [`dwbackup-v1.md`](dwbackup-v1.md).
- **S1**: decide whether quick unlock on Windows ships in M2 (DESIGN-opus §5.1 says M6) and keep
  `desktop_quick_unlock_provider` truthful either way.
- **S1**: the DashKit `EngineProtocol` grows by these calls in S1's adapter PRs, one domain per PR. `FakeEngine`
  and `WalletDemo.DemoEngine` follow the engine's rules for each call they implement (no fake success).

## 8. S1 implementation status (2026-10-06, branch `m2/s1-desktop-services`)

Calls that no longer return `NotImplemented`, with the decisions the open points above asked for:

- **Vault (§2.9)**, in `dw-vault`:
  - Slot B is the DEK sealed (XChaCha20-Poly1305, AAD `dw-vault/slot-b/v1` ‖ vault id ‖ network) under a random
    256-bit wrap key. `enroll_quick_unlock` returns that key and does not keep it. Re-enrolling replaces it.
  - The policy (spend limit, last passphrase time) is in the file twice: a plain copy for display while locked,
    and a copy sealed under the DEK that `authorize` checks. Editing the plain copy makes `authorize` fail with
    `vault.corrupt`; it cannot raise the limit or reset the 7-day clock.
  - `QuickUnlock` issues `Payment` and `Spend` up to the limit and `SignMessage`. Every other purpose is
    `vault.credential_required`. A wrong key is `vault.quick_unlock_unavailable` and does not count toward the
    passphrase throttle. The lock state does not change: on a locked vault the grant carries its own key, as a
    passphrase grant does.
  - Every successful passphrase check records the time. It is persisted (sealed) while slot B exists.
  - `recover_with_mnemonic` accepts a phrase that derives the wallet with standard BIP39 or with Core's
    derivation, and only for a wallet whose seed the vault holds (`vault.recovery_mismatch` otherwise). It copies
    the old file to `vault/vault.dwv.replaced-<unix time>` before it writes the new vault, so the old secrets stay
    recoverable with the old passphrase; that copy and the old vault's automatic backups stay
    (dwbackup-v1.md §2). It returns `wallet_not_found` for an unregistered id.
  - `destroy` deletes `vault.dwv`, its temp file and the slot O key. It keeps the replaced copies, which hold other
    wallets' seeds under an older passphrase; `status().replaced_vault_copies` counts them (`LockStatus.replacedVaultCopies`). On an encrypted vault it needs the passphrase. It is idempotent.
- **Windows quick unlock**: not in M2. `desktop_quick_unlock_provider` stays `Unavailable`. `enroll_quick_unlock`
  answers `vault.quick_unlock_unavailable` off macOS, because there is no biometric store the host can use there.
- **Desktop (§2.10)**, in the new crate `dw-desktop`:
  - Single instance: a `flock` on `$XDG_RUNTIME_DIR/<key>.lock` decides which process is primary, and a 0600 Unix
    socket `<key>.sock` carries a bounded frame (at most 64 arguments of 8 KiB each). The fallback directory is
    `<tmp>/dashwallet-<uid>` (0700, owner checked). A stale socket never blocks a new primary.
  - Linux autostart, URI schemes and notifications:
    - Autostart writes `$XDG_CONFIG_HOME/autostart/<app_id>.desktop`. Inside Flatpak it is `desktop.unsupported`
      (the Background portal is not built).
    - URI schemes: `$XDG_DATA_HOME/applications/<app_id>.desktop` plus the `mimeapps.list` defaults, then
      `update-desktop-database` when it is installed.
    - Notifications use `notify-send`. Clicks are reported where it has `--action`/`--wait`. Without
      `notify-send`, `DesktopNotifier.new` is `desktop.unsupported`.
  - **Tray: no backend is built** (StatusNotifierItem needs a D-Bus stack, the Windows icon needs a Win32 message
    loop). `TrayIcon.new` is `desktop.unsupported` on every OS, so hosts hide the tray options and keep the
    window.
  - Windows code paths are written but not compiled or run (UNVERIFIED): a named mutex plus a named pipe, the
    `HKCU\…\Run` value via `reg.exe` (instead of a Startup shortcut, which needs COM), `HKCU\Software\Classes`
    schemes, a toast through PowerShell (clicks not reported) and `WDA_EXCLUDEFROMCAPTURE`.
  - `decode_qr_codes`: `rqrr` over PNG/JPEG/BMP, at most 32 MiB and 40 MP. Works on every OS.
  - `Engine.export_logs`: zips `logs/*` and `<network>/logs/*` of the data root, the host's files under `app/`,
    and a `manifest.txt` (included and skipped files). It never replaces a file. The engine writes no log files;
    the desktop app (dw-app `logfile.rs`) keeps `logs/app.log` and up to three older files there.
