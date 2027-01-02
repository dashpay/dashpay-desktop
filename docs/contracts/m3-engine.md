> The Swift binding this contract names (dw-ffi, the generated `DashWalletCore.swift`, the `Sources/…` targets)
> and its Swift side (`m3-swift.md`) are retired; they are in git history (the Swift code before #1916).

# M3 engine contract (`dw-ffi`)

Contract-Version: 2

Status: **contract**, 2026-10-07. Milestone M3 "CoinJoin and the iOS Masternode Keys tool" (DESIGN-opus §5.1).
Code: `rust/crates/dw-ffi/src/api/{coinjoin,network_stats,masternode_keys}.rs`, the engine modules
`rust/crates/dw-engine/src/{coinjoin,masternode_keys}.rs`, the crates `dw-p2p` and `dw-coinjoin`, and the event of
§3. Generated Swift:
`Sources/DashWalletCore/Generated/DashWalletCore.swift`. The Swift side was `m3-swift.md` (retired).
Everything in [`m1-engine.md`](m1-engine.md) §1 (conventions) and [`m2-engine.md`](m2-engine.md) still applies.

**Scope change (2026-10-07).** Governance (R2) and the masternode list, ProTx flows, shared masternodes, tracked
masternodes and evonode tools (R3) were left to Dash Core by this change (repo CLAUDE.md "Product scope" then; DEC-01 of 2026-10-08 brings the owner-side flows back as milestone MG, DASHPAY §5a; operator-signed ProUpServTx and ProUpRevTx stay out). Their engine, FFI and
Swift code is not on `main`; it is kept on the branches `m3/r2-governance` and `m3/r3-protx`. The sections below
that described them are marked parked. From R3 only the iOS Masternode Keys tool (IOS-083) stays: `masternode_keys`
and `Vault.reveal_masternode_key`, implemented in `dw-engine/src/masternode_keys.rs`.

Every M3 call on `main` holds behaviour (**works**). Calls whose finished form needs Platform or the shielded
pool return `NotImplemented { call }` with a suffix: "move mixed coins" to the shielded pool uses `.shielded` and
lands with M4. Implementers do not change a signature without updating this file, m3-swift.md and the generated
bindings in the same change. `rust/crates/dw-ffi/src/api/m3_tests.rs` tests the calls' argument checks and
compares the §4 codes with this file.

## 0. Owners

| Owner | Scope (paths) |
|---|---|
| **R1 coinjoin** | crates `dw-p2p` and `dw-coinjoin`; `dw-engine/src/coinjoin.rs` (+ the CoinJoin parts of `send/` for `CoinSource::FullyMixedOnly` and of `keys.rs` for the recovery lookahead); FFI `coinjoin.rs`, `network_stats.rs`; event `CoinJoin`; console `coinjoin`, `coinjoinsalt`, `getcoinjoininfo`; regtest/testnet mixing (G6) |
| **R2 governance** | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| **R3 masternode keys** | `dw-engine/src/masternode_keys.rs`, FFI `masternode_keys.rs`, the vault's `with_revealed_seed`. The masternode list, ProTx, shared and tracked masternodes and evonode tools: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| **V1 view models** | `Sources/WalletFeatures/**` (m3-swift.md §3), fakes, `ServiceErrorCode.m3EngineCodes` users |
| **U UI** (later phase) | MacUI and CrossUI screens over V1's view models (UX-SPEC.md once it exists) |

There is no S owner in M3: each R owner also writes the DashKit wrappers (`Sources/DashKit/EngineClient+M3<Domain>.swift`)
and the WalletRuntime adapter (`Sources/WalletRuntime/M3/<Domain>Adapters.swift`) for its domain's protocols in
m3-swift.md §2, one file per domain.

## 1. Item → owner

Primary owner first, "+" = supporting owner. Every item also needs U (MacUI + CrossUI) unless it has no screen.
Items marked (rest) are partial rows whose M1/M2 part is done.

| Item | Area | Owner | Engine / service surface |
|---|---|---|---|
| QT-012 (rest) | CoinJoin tab and shortcut | V1 | `ShellModel` sections from Options (Wallet ▸ CoinJoin). The Masternodes and Governance tabs: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-016 (rest) | Settings ▸ "Unlock Wallet for mixing only" | V1 | `Vault.unlock(…, MixingOnly)` (M1) |
| QT-018 (rest) | Help ▸ CoinJoin information enabled | V1 | — (Swift text) |
| QT-022 (rest) | orange mixing-only lock icon | V1 | `VaultLockState::UnlockedMixingOnly` (M1) |
| QT-026 | governance clock | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-029 (rest) | tray / Dock "CoinJoin" entry | V1 | — |
| QT-041 | Overview CoinJoin panel | R1 + V1 | `coinjoin_status`, `start_mixing`, `stop_mixing`, event `CoinJoin` |
| QT-042 | progress formula + tooltip | R1 | `CoinJoinStatus.progress` (`dw-coinjoin` `progress`) |
| QT-043 | fully-mixed rule with the salt | R1 | `CoinJoinBalances.fully_mixed`, `UtxoFilter.fully_mixed_only` (M1), `coinjoin_salt`, `set_coinjoin_salt`, `generate_coinjoin_salt` |
| QT-044 | start (min balance, first-use hint, unlock for mixing), stop resets | R1 + V1 | `start_mixing` (`coinjoin.insufficient_funds`, `coinjoin.vault_locked`), `stop_mixing` |
| QT-045 | protocol, MN selection, BLS-verified `dsq` | R1 | `dw-p2p`, `dw-coinjoin` |
| QT-046 | CoinJoin options, live | R1 + V1 | `coinjoin_settings`, `set_coinjoin_settings`, `coinjoin_limits` |
| QT-047 | advanced UI, low-keys warning, popups toggles | V1 | Swift settings (QSettings equivalents); `keys_left` is `None` for HD wallets |
| QT-048 | mixing disabled conditions | R1 + V1 | `CoinJoinStatus.unavailable`; see §8 (backup gate not copied, DESIGN-opus §7.5) |
| QT-049 | per-wallet state, global options | R1 | per-wallet calls, per-network settings |
| QT-050 | session status text | R1 + V1 | `CoinJoinStatus.{status, sessions, queue_size}` |
| QT-051 | CoinJoin send page | R1 + V1 | `TxDraft` + `CoinSource::FullyMixedOnly` (M1) with the §5 rules |
| QT-061 (rest) | full unlock for a send, mixing-only kept | V1 + R1 | passphrase grant on a mixing-only vault (M2 rule: the lock state does not change) |
| QT-071 (rest) | CoinJoin page's coin control: fully mixed only | V1 + R1 | `utxos(UtxoFilter { fully_mixed_only: true })` (M1) |
| QT-112 | unlock for mixing only | R1 + V1 | `Vault.unlock(MixingOnly)` (M1); mixing stops with `stop_reason = VaultLocked` when the vault locks |
| QT-118 | Masternodes tab, filters, browsable without wallet | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-119 | list columns | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-120 | owned detection | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-121 | context menu | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-122 | details dialog | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-123 | Register wizard | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-124 | operator secret gate | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-125 | Update Service / Registrar / Revoke | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-126 | shared MN creation | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-127 | shared MN maintenance | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-128 | Governance tab, sources, title filter | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-129 | proposal columns, statuses | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-130 | context menu (raw JSON, URL, vote) | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-131 | vote dialog | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-132 | Create Proposal wizard | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-133 | Resume Proposals | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-134 | governance info panel | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-135 (rest) | Options ▸ CoinJoin tab | V1 | as QT-046 |
| QT-139 (rest) | Display ▸ Show governance clock | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-144 | Information: mempool; Network sub-tab | R1 + V1 | `network_stats` (R1), `NodeInfo` mempool `None` (M2). The Governance sub-tab: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-145 (rest) | console: CoinJoin commands | R1 | `console_execute` (M2). Governance and masternode commands: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| QT-153 (rest) | CoinJoin information explainer | V1 | — |
| IOS-030 (rest) | CoinJoin withdrawals group | V1 + R1 | `TxType` CoinJoin values (M2) |
| IOS-057 | recovery scan + move mixed coins | R1 + V1 | `coinjoin_recovery_scan`, `mixed_coins_sweep_plan`, `move_mixed_coins` (shielded: M4) |
| IOS-058 | mixing (decide) | R1 | **IN** (DESIGN-opus §7.1): everything under QT-041…051 |
| IOS-080 | MN list + detail, claimable balance, epoch blocks | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| IOS-081 | evonode status, credit withdrawal, unban with pending state | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| IOS-082 | tracked MNs + attached keys, tracked withdraw / unban | — | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** |
| IOS-083 | masternode keychain | R3 + V1 | `masternode_keys`, `Vault.reveal_masternode_key` (**works**) |

## 2. Calls

Status of every call: **works** unless marked otherwise. "In-memory read" calls are sync and must stay O(1)
(m1-engine.md rule 3); the rest are async.

### 2.1 CoinJoin (`coinjoin.rs`) — owner R1

| Call | Kind | Semantics | Errors (besides common) | Serves |
|---|---|---|---|---|
| `coinjoin_limits()` | sync, free | **works**. Denominations (largest first), `min_mixing_balance` 140001, collateral 10000…40000, option ranges, desktop defaults. | — | QT-044, QT-046 |
| `coinjoin_settings()` | sync | **works**. `CoinJoinSettings { enabled, multi_session, max_sessions, rounds, target_amount_dash, denoms_goal, denoms_hard_cap }`; off by default, with the other settings matching dash-qt. Per network, stored in app.sqlite. | — | QT-046, QT-049 |
| `set_coinjoin_settings(s)` | async | **works**. Validates, applies live, stores. `enabled = false` stops every wallet (`stop_reason = Disabled`). Rounds/target changes take effect at the next session. | `invalid_argument` | QT-046 |
| `set_mixing_target(wallet, target_dash)` | async | **works** (desktop command; not bound in dw-ffi). "Mix an amount": sets the network's target for this wallet's move, validated and stored as `set_coinjoin_settings`. The target is one setting for every wallet, so a change is refused while another wallet mixes or is stopping (a session of it still open); the check and the change are made under the lock `start_mixing` takes. An unchanged target is a no-op. | `invalid_argument`, `coinjoin.mixing_active` | U-06 |
| `coinjoin_status(wallet)` | sync | **works**. `CoinJoinStatus` (below). In-memory read of the status the engine refreshes once a second (the first read of a wallet computes it); re-query on `CoinJoin`. | — | QT-041…043, 048, 050 |
| `start_mixing(wallet)` | async | **works**. Idempotent. Needs `enabled`, a wallet with keys, balance ≥ 0.00162601 DASH (Core's minimum and the fee of the first transaction) and a vault that is unencrypted, unlocked or unlocked for mixing only. Runs while SPV syncs (status `SyncInProgress`, as Core). Refused while a move of the wallet's mixed coins (or its consolidation, or its move to Shielded, m4 `shield_mixed_coins`) runs, through its last broadcast: the move and mixing claim the CoinJoin account under one lock, so exactly one starts. | `coinjoin.disabled`, `coinjoin.watch_only`, `coinjoin.insufficient_funds{min_duffs}`, `coinjoin.vault_locked`, `coinjoin.move_running` | QT-044, QT-112 |
| `stop_mixing(wallet)` | async | **works**. Ends open sessions and releases coins whose signatures stayed in the wallet. Before handing off collateral or final-input signatures, the engine durably records their inputs. Those holds survive Stop, the observation timeout, and restart. Legacy CoinJoin denominations and collateral without tracked provenance receive the same protection. Idempotent. | — | QT-044 |
| `coinjoin_salt(wallet)` / `set_coinjoin_salt(wallet, hex)` / `generate_coinjoin_salt(wallet)` | async | Core `coinjoinsalt get/set/generate`. The salt is created at first use, imported from `cj_salt` with a Dash Core wallet (R1 adds this to `import_wallet_dat`), stored in app.sqlite. `set` is refused while mixing (`invalid_argument`). **works** (the wallet.dat import keeps `cj_salt`, or the older `ps_salt`). | `invalid_argument` | QT-043, QT-145 |
| `coinjoin_recovery_scan(wallet)` | async | **works**. IOS-057: raises the DIP9 CoinJoin account's lookahead and the BIP44 chains' to 1000, rescans from the birth height (a normal rescan: `rescan_progress`, `cancel_rescan`), returns `CoinJoinRecoveryReport { coinjoin_addresses_scanned, bip44_addresses_scanned, coinjoin_balance, new_transactions }` once the wallet's replay has ended as sends see it (the engine's report also carries `fully_mixed`; the desktop's carries `fully_mixed` and no `coinjoin_balance`). | `coinjoin.spv_not_running`; `invalid_argument` while another rescan runs; `rescan_interrupted` when its rescan is cancelled, also when a rescan started since has replaced it (dw-ffi reports it as `internal` until #694) | IOS-057 |
| `mixed_coins_sweep_plan(wallet, dest)` | async | **works**. Chunks of ≤ 500 inputs of the CoinJoin account's confirmed coins above 14,800 duffs, with fees, and the total split into `fully_mixed` and `not_fully_mixed` (the move takes both); `unconfirmed` counts the account's coins that wait for a confirmation. No chunk spends a coin with unconfirmed parents: with up to 500 inputs it could pass Core's ancestor limits (25 transactions, 101 kvB), and the wallet cannot count a mixing transaction's foreign parents. Reads coins only. Refused while the wallet mixes. `Shielded`: M4. | `coinjoin.nothing_to_move`, `coinjoin.mixing_active` | IOS-057 |
| `move_mixed_coins(wallet, dest, quote, grant)` | async | **works**. Runs the plan the user confirmed: `quote` is the plan's `quote_id`; under the coin fence the chunks' inputs must be the quoted ones and their fee no higher, else `coinjoin.plan_changed` (plan again; nothing signed, recorded or reserved); a quote is used once and a later plan replaces it. Broadcasts the plan's chunks to a fresh BIP44 receive address of the same wallet; `Spend` grant ≥ total. Stops at the first failing chunk and returns `MixedCoinsSweepResult { txids, moved, remaining, failure_code, unknown_txid }`. A chunk whose broadcast outcome is unknown (`coinjoin.broadcast_unknown{reason}`) may be on the network: `unknown_txid` names it, and its coins stay reserved from every spender until it resolves: a block or an InstantSend lock shows it (the wallet's own mempool record is no evidence: dash-spv hands a broadcast to the wallet before any peer has it, BL-76), or another transaction spends one of its coins in a block or InstantSend-locked, whether or not it pays the wallet (key-wallet's `TransactionsSwept` names a winner that pays only other addresses; with its block's height and hash, which the record keeps). Evidence in a block counts only while the SPV header chain holds that block (else the chunk is pending: a block a fork replaced, no header, no SPV). The record stays until the resolution is final (in a ChainLocked block of that chain, or InstantSend-locked): while it rests on a block that is not ChainLocked it holds nothing, and a reorg out of that block restores its pending state and its hold. The chunk is eligible for retry again only if it was not abandoned. A winner that pays only other addresses, in a block a fork replaces before a ChainLock and then mined again in the new branch, leaves the chunk pending for good (no event names it again; a rescan does not either): its other coins stay held, with no in-app way out but removing the wallet and importing it again (the removal deletes the sweep records), until the dead-tx unit's "forget this chunk". Abandoning it in Activity leaves its coins reserved until network evidence resolves it. Once the abandon mark is durable, reconnect and restart skip the chunk. To finish the move, use Resend in Activity. It clears the abandon mark durably and reuses the signed bytes while keeping the inputs reserved. No time limit resolves it: the signed transaction stays valid, and a peer may hold it. Every chunk's signed bytes are recorded in app.sqlite before the first broadcast, so the hold survives a restart. Pending chunks without an abandon mark replay their saved bytes on SPV reconnect, including startup, and through `resend_mixed_coins`. Only a definite refusal of the move's own first send of a chunk (`coinjoin.broadcast_rejected`) releases it; the chunks after the failing one were never sent and are released. Refused while the wallet mixes or a session of it is open (stop mixing first), and while another move runs; from its start to its last broadcast no mixing starts (`start_mixing`: `coinjoin.move_running`). `Shielded`: `NotImplemented{…move_mixed_coins.shielded}`; the move to Shielded is m4 `shield_mixed_coins`, after this contract's consolidation round when the CoinJoin account holds more than 50 coins. | `coinjoin.nothing_to_move`, `coinjoin.mixing_active`, `coinjoin.move_running`, `coinjoin.plan_changed`, `coinjoin.vault_locked`, `coinjoin.grant_invalid`, `coinjoin.no_peers`, `coinjoin.broadcast_rejected{reason}`, `coinjoin.broadcast_unknown{reason}` | IOS-057 |
| `mixed_coins_consolidation_plan(wallet)` | async | **works** (desktop command; not bound in dw-ffi). The consolidation round before a move to Shielded (dashwallet-iOS #1221): the CoinJoin account's confirmed coins above 14,800 duffs in the fewest balanced chunks of ≤ 500 inputs (ordinary transactions, `SWEEP_MAX_INPUTS`; a separate cap from the later shield asset lock's 50 inputs, `MAX_LOCK_INPUTS`), each paying one fresh address of the same CoinJoin account. Refused as pointless (`coinjoin.nothing_to_move`) when the coins it would take fit one shield lock (≤ 50) or its chunks would not leave fewer coins. `MixedCoinsConsolidationPlan { total, chunks, fully_mixed, not_fully_mixed, coins_after, unconfirmed }`: `coins_after` counts the account's coins once the round confirms, `unconfirmed` the coins left out until they confirm (InstantSend-locked or not, as the move). Reads coins only. | `coinjoin.nothing_to_move`, `coinjoin.mixing_active` | IOS-057 |
| `resend_mixed_coins(wallet, txid?)` | async | **works** (desktop command; not bound in dw-ffi). "Try again" on a chunk of unknown outcome: sends the transaction recorded for it (`txid`), or for every eligible chunk (`null`), byte for byte; no grant, nothing signed. Returns `MixedCoinsResend { txid, state }[]`: `sent` (the network took it), `unknown` (no verdict, or refused this time: a refusal of a send again proves nothing, the record and its hold stay), `resolved` (in a block or InstantSend-locked, or beaten to a coin by a transaction in a block or InstantSend-locked; the record is dropped once that is final, in a ChainLocked block or InstantSend-locked, and kept before then so a reorg makes the chunk pending again; also a `txid` the wallet no longer records). Reconnect and startup replay skip any chunk whose Abandon mark is saved. Those chunks keep their inputs reserved until the same network evidence resolves them. An explicit retry through this call is refused while the abandon mark remains. Activity Resend clears the mark and retries the saved bytes. Refused while a move of the wallet runs. | `coinjoin.move_running`, `tx_action.refused{already_abandoned}` | IOS-057 |
| `consolidate_mixed_coins(wallet, quote, grant)` | async | **works** (desktop command; not bound in dw-ffi). Broadcasts the consolidation plan's chunks with the `move_mixed_coins` rules (its quote, grant, fence, replay guard, durable reservations, stop at the first failure) and returns `MixedCoinsSweepResult`. The outputs never leave the CoinJoin account. | as `move_mixed_coins` | IOS-057 |

`CoinJoinStatus`:

- `state` `Idle | Mixing | Stopping`; `stop_reason` `UserRequested | VaultLocked | WalletUnloaded |
  SessionClosed | Disabled`.
- `unavailable` `Disabled | WatchOnly | InsufficientFunds{min_duffs}` ("(Disabled)" button). A locked vault is not
  "unavailable": the host offers "Unlock wallet for mixing only" and, if declined, shows "Wallet is locked and user
  declined to unlock. Disabling CoinJoin.".
- `balances { anonymizable, denominated, normalized_anonymized, fully_mixed }`: Core's names
  (`GetAnonymizableBalance`, …); `fully_mixed` is the panel's "CoinJoin Balance" and mixing progress, not a
  spendable balance. The M1 `WalletBalances.coinjoin` becomes this value (§5). `denominated` and `fully_mixed` count
  denominations on BIP44 receive and change addresses too, where dash-qt mixes. `mixable_unfinished` counts only
  the CoinJoin account's denominations that are not fully mixed: what mixing in this wallet can still finish.
  The desktop facade and `dwcli coinjoin-status` also report `pool_balance`, the confirmed part of the
  wallet balance held by CoinJoin accounts or in ordinary-account denominations. This includes
  coins reserved by mixing and omits coins outside the confirmed bucket. A coin the wallet signed
  into a mixing round stays in it, and in `WalletBalances.confirmed`, after the network's InstantSend
  lock of the round arrives and until the wallet sees the round's transaction, which then replaces it
  with its outputs (#1682); nothing offers that coin for spending meanwhile. The desktop facade's
  `used` flag also sees past payments to CoinJoin accounts, so a wallet that spent its last coin
  in the pool can still show the pool.
  Both also split `pool_balance` for Home: `mixed_balance` is its fully mixed denominations (Mixed), and
  `mixing_balance` is the rest of the pool plus, while the mixer runs, the confirmed or InstantSend-locked plain coins it will
  take up to the target, after what the pool's own unfinished coins already take of it (Mixing). Stopping
  drops that plain part; denominations already made stay in `mixing_balance` until they are fully mixed.
  `plain_mixable` is what mixing could still use of the confirmed or InstantSend-locked, unlocked plain coins (Core's anonymizable
  rule over them): the most a target raise can earmark, and what "Mix an amount" is bounded by.
- `progress { overall_percent, denominated_percent, partially_mixed_percent, mixed_percent, average_rounds }` with
  dash-qt's formula (research 02 §9.2): `max = min(anonymizable + fully_mixed, target)`; parts are
  `min(1, x/max)·100` for denominated (weight 1), normalized (weight rounds) and fully mixed (weight 2);
  `overall = Σ ceil(part·weight/(3+rounds)·100)/100`, capped at 100. Golden vectors
  `testdata/coinjoin_progress.json` (R1 adds them, checked against dash-qt's code path).
- `amount_and_rounds { amount, rounds, insufficient_inputs }`, `submitted_denominations`, `sessions[] {
  pro_tx_hash, service, denomination, state (PoolState), entries, last_message (PoolMessage) }`, `status`
  (Core's `strAutoDenomResult` as `CoinJoinStatusCode`, with `Masternode{message}` for "Masternode: …"),
  `queue_size`, `keys_left` (`None`: HD wallets have no keypool).

Coordinator handoffs are recorded in the wallet's local database before any signed bytes leave.
A session may reuse the exact collateral transaction while its input is still unspent. It cannot
sign another collateral transaction with that input. The one-hour observation timer cleans up
session claims and leaves the durable records in place. Funding transactions use the durable
sweep journal so their inputs also survive a lost broadcast response or restart.

`return_from_mixing_plan(wallet)` and `return_from_mixing(wallet, quote, grant)` are the engine's
explicit recovery path, exposed by `dwcli move-mixed --held`. The quote covers only confirmed
CoinJoin inputs held for a possible coordinator spend, with the same fee, approval and freshness
checks as a regular sweep. Session activity, other reservations, locks and exclusions still apply.
The return pays fresh Core addresses of the same wallet. Its outputs wait for confirmation before
Core selection can use them. Only observed network spends or a confirmed return resolve the coins.

### 2.2 Governance — owner R2

**Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** `governance_params`, govsync, proposals, votes, proposal creation, `governance_info` and
`governance_clock` are not on `main`.

### 2.3 Masternode list — owner R3

**Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** `masternode_network_defaults`, `masternode_list_state`, `masternodes(query)` and
`masternode_detail` are not on `main`. The Information window's masternode and EvoNode counts stay
(`NodeInfo.masternodes/evonodes`, M2; `NetworkStats.masternodes/evonodes`, §2.6).

### 2.4 Provider transactions — owner R3

**Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** Registration, Update Service/Registrar, Revoke and the v24 shared-masternode calls are not on
`main`.

### 2.5 Masternode keychain (`masternode_keys.rs`) — owner R3

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `masternode_keys(wallet, role, start, count)` | async | **works**. Derived provider keys of `role` (`Owner|Voting|Operator|PlatformNode`) for indexes `start..start+count` (`count ≤ 100`): path, address (secp256k1 roles), public key, legacy BLS form (operator), platform node id (platform node). Public data, no grant. Paths (DIP3/DIP9, key-wallet `AccountType::Provider*Keys`): `m/9'/coin'/3'/1'/i` voting, `2'` owner, `3'` operator (BLS), `4'` platform node (ed25519, hardened child `i'`); `coin` 5 on mainnet, 1 elsewhere. Platform node keys are read from the 20 keys platform-wallet pre-derives at import (SLIP-10 has no public derivation); indexes past the pool are left out. Payout keys are BIP44 addresses and are not listed. | `invalid_argument`, `masternode.watch_only` (no provider account) | IOS-083 |
| `Vault.reveal_masternode_key(wallet, role, index, grant)` | async | **works**. One private key of a wallet's derived key. `RevealSecret` grant for that wallet, consumed; the vault decrypts the seed for this one derivation (`Vault::with_revealed_seed`). `RevealedMasternodeKey { private_key_hex, wif?, tenderdash_key? }` as bytes: WIF for secp256k1 roles, the Tenderdash form (base64 of seed ‖ public key) for platform node keys. | `masternode.watch_only`, `vault_locked`, `grant_invalid` | IOS-083 |

Tracked masternodes with attached keys (IOS-082) and the evonode tools (IOS-080, IOS-081): **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).**

### 2.6 Network sub-tab (`network_stats.rs`) — owner R1

| Call | Kind | Semantics | Errors | Serves |
|---|---|---|---|---|
| `network_stats()` | sync | **works** (quorums: platform-wallet has no quorum-list accessor at the pin, so the list stays empty; hosts show it as unavailable). `NetworkStats { credit_pool: None, instantsend: None, masternodes, evonodes, best_chainlock, quorums[] { llmq_name, llmq_type, active, health_percent, rotated } }`. Credit pool and InstantSend counters need a full node (§7); quorums come from the synced list's quorum entries (empty before). In-memory read; re-query on `Sync`. | — (`SyncError` domain) | QT-144 |

## 3. Events (additions to `EngineEvent`)

| Event | When | Host reaction | Emitter |
|---|---|---|---|
| `CoinJoin { network, wallet_id }` | Mixing state, sessions, status code, balances or progress of the wallet changed. ≤ 1 Hz per wallet (dash-qt's 1 s panel timer), trailing edge kept. | re-query `coinjoin_status` | R1 |

A re-query signal (DashKit: not lifecycle; `EventBus` may coalesce it). `HistoryChanged`/`Balances` still fire for
the transactions mixing creates. The `Governance` and `Masternodes` events: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).**

## 4. Error codes

Common codes unchanged (m1-engine.md §4). Domain codes (a dw-ffi test compares these rows with the enums; a Swift
test compares them with `ServiceErrorCode.m3EngineCodes`):

| Domain enum | Codes |
|---|---|
| `CoinJoinError` | `coinjoin.disabled`, `coinjoin.watch_only`, `coinjoin.insufficient_funds`, `coinjoin.vault_locked`, `coinjoin.grant_invalid`, `coinjoin.nothing_to_move`, `coinjoin.mixing_active`, `coinjoin.move_running`, `coinjoin.plan_changed`, `coinjoin.spv_not_running`, `coinjoin.no_peers`, `coinjoin.broadcast_rejected` |
| `MasternodeError` | `masternode.watch_only`, `masternode.vault_locked`, `masternode.grant_invalid` |

`GovernanceError` and the other `masternode.*` codes: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).**

`network_stats` uses `SyncError` and adds no code. Parameters the UI shows (review M-5 rule), forwarded by DashKit in
`ServiceError.parameters`: `min_duffs`.

## 5. Changes to M1/M2 behaviour

- **`CoinSource::FullyMixedOnly` (R1).** Stops returning `NotImplemented`. Candidates: coins of the CoinJoin account
  that pass the QT-043 rule, confirmed or IS-locked. The draft has **no change output**: the difference between the
  inputs and the recipients becomes fee (dash-qt CoinJoin page); `TxEstimate.fee` shows it, and `TxEstimate.left_over` names the part of it beyond the draft's rate for the transaction's size (U-06b; dw-app and the renderer, not the dw-ffi record), so an exact payment has a positive `fee` and a zero `left_over`, and `send.absurd_fee`
  still caps it. The transaction is stored with the DS=1 mark so history shows `CoinJoinSend`. A `ChangePolicy`
  other than `Auto` is refused with `invalid_argument` for this source.
- **`WalletBalances.coinjoin` (R1).** Becomes `CoinJoinBalances.fully_mixed` (the M1 doc comment says the rule was
  not applied yet).
- **`UtxoFilter.fully_mixed_only` and `Utxo.coinjoin_rounds` (R1).** Use the real rounds (input-chain walk) and the
  salt rule.
- **Import (R1).** `import_wallet_dat` stores the `cj_salt` record as the wallet's CoinJoin salt.
- **Vault (R1).** A vault that locks while a wallet mixes stops it (`stop_reason = VaultLocked`). Mixing signs with
  the mixing-only scope (`AccountType::CoinJoin` keys and collateral inputs only); a send from a mixing-only vault
  still needs a passphrase grant and leaves the lock state as it was (M2). Denomination and collateral
  transactions made from BIP44 coins are signed with `Vault::mixing_funding_signer` (scope
  `CoinJoinFunding`: CoinJoin-account and BIP44 paths, no grant), as Core lets a mixing-only unlock create them;
  the engine uses it only for transactions whose outputs all pay the wallet.
- **Restore lookahead (R1).** Every wallet scans the DIP9 CoinJoin account and the BIP44 and BIP32 chains with gap
  1000 (DESIGN.md R2). One an earlier build scanned with less is raised and replayed once from its birth.
- **`NodeInfo.masternodes/evonodes`** keep their M2 meaning.
- **Console (R1).** The commands listed under "CoinJoin" in `dw-console`'s table become available (Core result
  shapes, the redaction list unchanged). "Governance", "Masternode" and "Evo" stay unavailable: **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).**
- **Vault grants.** The `MasternodeOp` and `Governance` grant purposes of m1-engine.md are removed with the parked
  domains; the keychain reveal uses `RevealSecret`.

## 6. Crates

| Crate | Owner | Now | To build |
|---|---|---|---|
| `dw-p2p` | R1 | `commands` (wire names verified against Core `protocol.cpp`) | `codec`, `session` (handshake incl. `senddsq`, ping, rate limit), `peers` (from the SPV list), `proxy` (after U1) |
| `dw-coinjoin` | R1 | `denoms`, `settings` (ranges, defaults, validation), `status` (`PoolState`, `PoolMessage` wire order, status codes) | `rounds`, `progress`, `planner`, `messages`, `queue`, `session`, `client`, `recovery` |
| `dw-governance`, `dw-protx` | R2, R3 | **Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).** The keychain paths live in `dw-engine/src/masternode_keys.rs`. | — |

`dw-p2p` public API the engine's CoinJoin uses: `Session::connect(addr, network, SessionConfig) -> Result<Session>`,
`Session::send(command, payload)`, `Session::subscribe(&[command]) -> Receiver<(command, payload)>`,
`Session::close()`, and a `PeerPicker` over a masternode-list snapshot (`masternodes()`, a "recently used" ring).
The snapshot comes from the engine (dash-spv's `masternode_list_engine`, exposed through platform-wallet's SPV
runtime as M2's `count_masternodes` already reads it).

## 7. Full-node-only features (DESIGN-opus §1.14)

| Feature | M3 answer |
|---|---|
| Mempool count/usage, credit pool, InstantSend counters | `None` (`NodeInfo`, `NetworkStats`). |
| CoinJoin own-collateral check | Approximated: our collateral is valid when confirmed, the right amount and unspent in our view (Core checks its mempool). |

## 8. Decisions and open points

- **IOS-058: mixing is IN** (DESIGN-opus §7.1). If G6 fails, mixing ships as "Experimental" (off by default);
  balance and "move mixed coins" stay.
- **QT-048: the automatic-backup gate is not copied** (DESIGN-opus §7.5, research 02 §21 quirk 10). Our wallets are
  HD with no keypool to exhaust, so `keys_left` is `None` and no "low keys" warning fires; the only "disabled"
  states are `CoinJoinUnavailable::{Disabled, WatchOnly, InsufficientFunds}`. The parity row records this as a
  deliberate deviation.
- **Governance and masternode management were Dash Core's** (repo CLAUDE.md "Product scope" at the time): **Parked (branches `m3/r2-governance`, `m3/r3-protx`).** Superseded by DEC-01: the owner-side flows are milestone MG (DASHPAY §5a); the operator side stays with the node and its CLI.
- **CoinJoin output chain.** DIP9 CoinJoin account (DESIGN.md R2, overriding Fable's BIP44 default).
- **G6** gate: DESIGN-opus §6. G7 (governance sync) is parked with governance.

## 9. G7 — mainnet governance sync measurement (R2)

**Parked — Dash Core scope (branches `m3/r2-governance`, `m3/r3-protx`).**
