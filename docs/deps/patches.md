# Forked, git-pinned and patched dependencies

This file is the one place that lists every dependency this repository builds
from a fork, a git revision or a patch: what is pinned and where, what each
fork carries beyond upstream, whether upstream has taken it, and what has to
happen for the pin to go. The aim is to stay close to the latest upstream
releases and carry as few patches as possible.

Last full check: 2026-12-07, against `main` at
`3dab5d1c9958640c30843c42a625f606c4c6fd82`. The two fork pins, their distances
to upstream (as of 2026-12-22) and the states of the upstream PRs were refreshed on 2026-12-23. Re-run the inventory before trusting it:

```sh
git grep -n 'git =' -- '*.toml'                       # direct git pins
git grep -n '^\[patch' -- '*.toml'                    # Cargo [patch] sections
git grep -n 'patchedDependencies\|pnpm.patches' -- '*.json' '*.yaml'
grep -o 'source = "git+[^"]*"' rust/Cargo.lock | sort -u   # incl. transitive
```

## Summary

| Dependency | Pin | Closest upstream | Fork-only work | Drop plan |
|---|---|---|---|---|
| 8 crates from a fork of `dashpay/platform` | `PastaPastaPasta/platform` rev `272c47d916` | Platform 5.1.3 desktop port with the existing integration topics and selected 5.1.3 fixes | 92 non-merge commits (118 with merges) past current `v5.2-dev`; 3 topics have no upstream PR, 3 were closed with rust-dashcore's dismissals | Merge the open upstream PRs in §1, file the 3 unfiled topics, settle dismissals (§2), then repin to an upstream revision (own funds-path PR, checks per #1030) |
| 5 crates from a fork of `dashpay/rust-dashcore` (+ repeats in 3 crates) | `PastaPastaPasta/rust-dashcore` rev `22f5d46835` | `dev@385d0d05e6` (2026-12-02) plus 25 commits; lockfile version `0.47.0` | 16 commits tied to upstream PRs #1509–#1523, two for opt-in filter retention, one for #1707, one for late block reports, #1545 and #1544 from `dev`, one for the order in which the first filter batch is stored, and #1711 from `dev` (§2) | #1509, #1512, #1519, #1544, #1545 and #1711 have merged upstream, #1602, #1707 and #1713 are open. The others were declined or closed: the app has to move to upstream's design or keep them for good (§2). Next pin bump moves to a `dev` revision (own funds-path PR) |
| `grovedb-commitment-tree` (dev-dependency) | `dashpay/grovedb` tag `v7.0.0` | The tag is the current upstream release; platform pins the same tag | None — not a fork | Follow platform's grovedb pin; use crates.io if grovedb publishes 7.x there (§3) |
| `tools/drive-disconnect-fee-probe` | fork platform rev `272c47d916` | Same as the app pin | None of its own | Live manual tool with a CI pin check (§4) |
| `tools/trust-spike/pin` and `tools/trust-spike/dev` | upstream platform `bc41f1bc23`, upstream rust-dashcore `40268cc040` and `c19973abb0` | All three are plain upstream commits | None — no forks | Frozen research probes; keep for reproducibility, delete only with the research report (§5) |
| 5 transitive git sources in `rust/Cargo.lock` | via the platform and rust-dashcore pins | Upstream `dashpay/*` repos | None of ours | They follow the two fork pins; nothing to drop here directly (§6) |

There are no Cargo `[patch]` sections and no pnpm patches anywhere in the
tree (checked 2026-12-07 with the commands above).

Nothing was dropped in the change that added this file. Each candidate was
checked (§7): the two app fork pins are funds paths and move only in a
reviewed repin, the grovedb pin is already an upstream release tag, and
neither tool is dead. Two fork topics merged upstream on 2026-12-07
(platform #6644, rust-dashcore #1509); they leave the forks at the next
repin, not before.

## 1. Fork of `dashpay/platform`

### Where it is pinned

All eight lines are in `rust/Cargo.toml` (`[workspace.dependencies]`), at rev
`272c47d916d5a3ec34093ebb3ebe0065f9c42828` of
`https://github.com/PastaPastaPasta/platform`:

| Crate | Line |
|---|---|
| `platform-wallet` | 24 |
| `platform-wallet-storage` | 27 |
| `dash-sdk` | 29 |
| `dpp` | 33 |
| `dash-context-provider` | 34 |
| `drive` | 38 |
| `rs-sdk-trusted-context-provider` | 44 |
| `platform-encryption` | 47 |

`rust/Cargo.lock` resolves every platform workspace crate (version `5.1.1`)
to that one source. The fork's own `Cargo.toml` at that rev pins rust-dashcore
to the same fork rev the app uses (§2), so the graph holds one copy of every
dashcore type.

### Closest upstream, and how far behind

The rev is eight commits past `019555a032`: three that only change tests of
`platform-wallet`, so that they compile and pass again, three that move the
rust-dashcore pin, one that checks a shielded identity create's keys, and one
that pays the network's new minimum fee for asset locks. `019555a032` is the head of `feat/desktop-retain-filters`
after two fork PRs merged into it: [PastaPastaPasta/platform#1](https://github.com/PastaPastaPasta/platform/pull/1)
(`1360dfe68d`, the Shielded token journal hook and vault keyset entry point)
and [PastaPastaPasta/platform#2](https://github.com/PastaPastaPasta/platform/pull/2)
(`475525a6f0`, funding key pools restored on load), joined by the merge
`019555a032`. Both commits sit on `22720f205a`, which is two rust-dashcore pin
updates on top of `fix/desktop-pin-shielded-receipts` at `5c86e7d5fc`, three
commits past the desktop integration pin `f91a62bdb2` from
`integration/dashwallet-desktop-9`: `v5.2-dev` at `646273dd29` (2026-11-26)
with the `v5.1.1` release merged in, plus the desktop wallet topics below.
`git describe` at the rev gives `v5.1.1-170-gee2ffd000b`. The latest upstream
release is `v5.1.2` (2026-12-18). The pin has `v5.1.1` as an ancestor and is
10 commits behind `v5.1.2`. Against `v5.2-dev@a26de149ba` (2026-12-22) it is 118 commits
ahead (92 non-merge) and 572 behind (upstream has moved on since
2026-11-26). None of the eight crates is on crates.io in this form
(`dash-sdk` and `platform-wallet` do not exist there; the crates.io `dpp` and
`drive` are unrelated crates), so a registry version is not an option today.

### What the fork carries, by topic

First-parent history from `v5.1.1` is a series of topic merges. Each row is
one topic; appendix A lists every fork-only commit. "Upstream" is
`dashpay/platform` targeting `v5.2-dev` unless noted.

| Topic (why it exists) | Fork commits | Upstream status | Drop condition |
|---|---|---|---|
| Restore the asset-lock funding key pools (identity, invitation, address and shielded top-up keys) on a SQLite load, so a queued lock past the first gap window resumes and no used credit key is handed out again (#2275) | `475525a6f0` | **Not filed.** Fork PR [#2](https://github.com/PastaPastaPasta/platform/pull/2) only | File an upstream PR or record why it stays desktop-only |
| Asset locks pay 100 duffs per byte, the minimum relay fee of Dash Core v24.1 (dashpay/dash#8303) | `272c47d916` | Merged as [#6499](https://github.com/dashpay/platform/pull/6499) (`429a000c31`), which also covers the other Core builders | Drops at the next repin to 5.2 |
| Separate shielded receipts from same-batch sends and change | `5c86e7d5fc` | [#6886](https://github.com/dashpay/platform/pull/6886) | Repin to an upstream revision containing the receipt fix |
| Export `AssetLockBuildAmount` so the host can build drain-all asset locks | `e3371ee509` | [#5784](https://github.com/dashpay/platform/pull/5784) closed unmerged; the export landed with [#6750](https://github.com/dashpay/platform/pull/6750), **merged** | Drops at the next repin |
| Persist coins a block re-scan credits, incl. UTXO restore into the deriving account | 27 commits, `bcb17a4007`…`bed09ba7a1` (appendix A) | [#5792](https://github.com/dashpay/platform/pull/5792) closed unmerged; partly superseded by [#6847](https://github.com/dashpay/platform/pull/6847), **merged**. That one persists the coins a block credits to a known transaction, without the separate `rescan_utxos` field and store path | Before dropping: compare a re-scan below the stored checkpoint, reorgs, and a coin added to a transaction finalized without a record |
| Bump rust-dashcore to a dev rev and adapt to its key-wallet API | `4c34bde861`, `9c2c4cd59d` | Merged as [#5951](https://github.com/dashpay/platform/pull/5951); the fork's later pin bumps past it are integration-only (below) | Goes with the next repin |
| One live shielded store per file (owner-only lock file) | `08e6060b3f`, `403dc17796` | #6257 closed unmerged; superseded by [#6642](https://github.com/dashpay/platform/pull/6642), **merged** | Drops at the next repin |
| Fund platform addresses from a shielded lock's remaining value | `51a79be059`, `295d718116` | #6258 closed unmerged; superseded by [#6644](https://github.com/dashpay/platform/pull/6644), **merged 2026-12-07** | Drops at the next repin |
| Restore only InstantSend locks stored as verified | `3f1f4c40fd` | Open PR [#6259](https://github.com/dashpay/platform/pull/6259) | Merge #6259 |
| Keep a sync pass off wallets removed, re-keyed or cleared after its list | `a11f853d73`, `4eaac1195d`, `153632e3bd` | [#6260](https://github.com/dashpay/platform/pull/6260) closed unmerged; upstream says [#5277](https://github.com/dashpay/platform/pull/5277), **merged**, already fixes these races | Drops at the next repin, once that is confirmed |
| Keep a DashPay contact payable after it rotates its payment xpub (retired-pool migration) | `fe5b9da942`, `bf0a21c98b`, `3990aecd97`, `ed1eba509e`, `7c9ead8566` | Open PR [#6264](https://github.com/dashpay/platform/pull/6264), stacked on the #6259 branch | Merge #6259, then #6264 |
| Let a host see and refuse each shielded note spend before broadcast (dispatch hook) | `0d5b6e6aee`, `6686a97fb1` | Open PR [#6265](https://github.com/dashpay/platform/pull/6265) | Merge #6265 |
| Ask the dispatch hook to admit each shielded re-broadcast | `6d9964905f` | Open PR [#6266](https://github.com/dashpay/platform/pull/6266), stacked on #6265 | Merge #6265, then #6266 |
| Forward key-wallet dismissal and sweep calls to the host | `37b51d4426`, `7ed1543c45`, `9d6ab972cc` (+ pin bumps inside the topic) | [#6269](https://github.com/dashpay/platform/pull/6269) closed unmerged, as rust-dashcore did not take the dismissal calls (§2) | Follows the decision on dismissals in §2 |
| Release the wallet's store on shutdown | `82f9df97be` | #6270 closed unmerged; superseded by [#6645](https://github.com/dashpay/platform/pull/6645), **merged** | Drops at the next repin |
| Spend shielded notes with a caller-held keyset | `5c55795817` | Open PR [#6271](https://github.com/dashpay/platform/pull/6271), stacked on #6266 | Merge #6266, then #6271 |
| Persist the wallet's dismissed transactions (`core_dismissed_txids`) | `4782e987a1` | [#6293](https://github.com/dashpay/platform/pull/6293) closed unmerged, as rust-dashcore #1522 was; its migration numbers now collide with `v5.2-dev`'s | Follows the decision on dismissals in §2 |
| Store key-wallet's dismissals and restore them on load | `8d6fef56dc` | [#6302](https://github.com/dashpay/platform/pull/6302) closed unmerged with #6269 and #6293, which it needs | Follows the decision on dismissals in §2 |
| Expose each shielded pass's anchor evidence; judge heightless held spends on the pass's tree bounds | `a8f434b83a`, `7afb1971c0` | **Not filed.** No upstream PR (searched 2026-12-07); the branch exists only as `feat/platform-wallet-shielded-pass-evidence` in the integration merges | File an upstream PR or record why it stays desktop-only |
| Keep a coin a block spent from coming back (block-spend capture through truncations) | 9 commits, `df00fefcb0`…`2519b5c6aa` (appendix A) | **Not filed.** The integration merge subject itself says "unfiled"; no upstream PR matches (searched 2026-12-07) | File an upstream PR or record why it stays desktop-only |
| Take an identity created from the shielded pool only when it holds the keys the create submitted | `ee2ffd000b` | **Merged upstream** 2026-12-23 as `35001f3` ([#7470](https://github.com/dashpay/platform/pull/7470)) | Drops at the next repin past it |
| Integration-only commits: rust-dashcore pin bumps to the fork head, migration renumbers (V024/V025/V026), build and test fix-ups against the assembled tree, the locked dependency graph, and the pins for ChildIndex compatibility and filter retention | `c2bce5e157`, `2084f6f769`, `d810560213`, `5e23589756`, `c064ecf0dc`, `0545bcc9c2`, `9d9e6dbcbb`, `8dbae38ea9`, `482b057011`, `81e0161f40`, `b36e448137`, `2754352923`, `7f0a1b0c37`, `45917cead2`, `f91a62bdb2`, `37bdcbe91f`, `22720f205a`, `e11c3337df`, `6b929f18aa`, `e790033994`, `fba1ead823`, `f78c46554c`, `5e4fde868b` | Nothing to file: they exist only to assemble the topics above | They die with the integration branch at the next repin; the migration numbers must be reconciled with whatever upstream ships |

The "just before ChildIndex" pin is deliberate: upstream `v5.2-dev` has since
taken rust-dashcore's `ChildIndex` refactor (#1328 there), which the desktop
tree does not build against yet.

### Why plain upstream does not work today

The engine uses fork-only surface directly — for example
`platform_wallet::wallet::asset_lock::AssetLockBuildAmount` in
`rust/crates/dw-engine/src/platform/registration_flow.rs` (the #5784 topic) —
and it assumes the persister semantics the storage topics add: verified-lock
restore (#6259), the `core_dismissed_txids` table the desktop store repair
already knows by name (`rust/crates/dw-engine/src/store_repair.rs`), re-scan
credits surviving a restart (#5792), and block-spent coins staying spent
(the unfiled topic). `v5.2-dev` has since gained the #5784 export and part of
#5792 (#6847). Building against `v5.1.1` or `v5.2-dev` today would still lose
the rest on funds paths.

#1030 also still applies in updated form: `v5.1.1` targets rust-dashcore
`v0.46.1`, while this pin builds the merged platform code against the
rust-dashcore fork at `22f5d46835` (a `dev`-line `0.47.0`), a combination
upstream has never built. Current `v5.2-dev` pins rust-dashcore
`61757e8d6d`, so the next repin should target the rust-dashcore
rev its platform base actually pins, and run the platform crates' own test
suites against it, as #1030 asks.

### Plan to drop it

1. Merge the open upstream PRs above (#6259, #6264, #6265, #6266, #6271,
   #6886).
2. File upstream PRs for the unfiled topics (funding key pools, shielded pass
   evidence, block spends) and for what #6847 leaves open of #5792, or
   explicitly accept them as a permanent desktop delta and shrink the fork to
   just those. The dismissal topics (#6269, #6293, #6302) follow §2.
3. Repin in its own reviewed funds-path PR to the upstream revision that
   contains the above, taking the rust-dashcore rev that base pins (#1030),
   reconciling storage migration numbers, and porting to `ChildIndex`.
   The topics upstream has (#5951, #6642, #6644, #6645, #6750 for #5784,
   #5277 for #6260) fall away at that point.

## 2. Fork of `dashpay/rust-dashcore`

### Where it is pinned

Rev `22f5d46835d85a45f89f75326ca4ffeb2dc2211c` of
`https://github.com/PastaPastaPasta/rust-dashcore`, repeated in four files so
each crate resolves the same source with its own feature set:

| File | Lines | Crates |
|---|---|---|
| `rust/Cargo.toml` | 52–56 | `dashcore`, `key-wallet`, `key-wallet-manager`, `dash-spv`, `dashcore-rpc` |
| `rust/crates/dw-compat/Cargo.toml` | 12–13 | `dashcore`, `key-wallet` (`default-features = false`) |
| `rust/crates/dw-message/Cargo.toml` | 12, 18 | `dashcore` (dependency and dev-dependency) |
| `rust/crates/dw-uri/Cargo.toml` | 13 | `dashcore` |

It is exactly the rev the platform fork pins (§1), on purpose: a second
rust-dashcore source would duplicate every dashcore type in the graph.

### Closest upstream, and how far behind

The fork is upstream `dev` at `385d0d05e6` (2026-12-02, #1421) plus the 25
commits below. The lockfile records the crates as version `0.47.0`, i.e. the
unreleased dev line past `v0.46.1`. The latest upstream release is
`v0.46.1` (2026-11-23) on the `master` line, which has diverged from `dev`:
against `v0.46.1` the fork is 168 ahead and 66 behind, so "the release" is
not a drop-in target until upstream next releases from `dev`. Against
`dev` at `3e49448a38` (2026-12-22) the fork is 68 behind. Among them are the
#1509, #1512, #1519, #1544 and #1545 squash merges, #1601, the post-quantum key work
(#1612–#1620) and the `ChildIndex` refactor (#1328, #1581) that the platform
pin deliberately stops before. None of these crates is published on crates.io.

### What the fork carries

The first 16 commits are linear cherry-picks titled `Merge #NNNN`, one per
upstream PR topic, plus four test/fix follow-ups that ride with their topics
(same files as the topic they follow). In order:

| Commit | Change | Upstream status |
|---|---|---|
| `cb52a21a`, `226702f4` | dash-spv: certify a wallet only over scripts its batch tested (#1511) | [#1511](https://github.com/dashpay/rust-dashcore/pull/1511) closed unmerged. Related rescan-certification work merged as #1543; the remaining script-matching follow-up is open PR [#1602](https://github.com/dashpay/rust-dashcore/pull/1602). Keep the fork commits until #1602 lands |
| `0771b5da` | key-wallet: add `Signer::approve_inputs` (#1509) | **Merged upstream** as the single squash commit `757bcfd1bc914a206564c93a419bcbb3b3691423` on `dev` (2026-12-07, [#1509](https://github.com/dashpay/rust-dashcore/pull/1509)). The fork cherry-picked an earlier state of the PR: it does not refuse a signer that cannot sign sighashes before asking it to approve inputs, which the merged version does. The next pin bump moves the fork's approve-inputs topic to upstream `757bcfd1bc` |
| `429f70ee` | dash-spv: opt-in mempool relay while filters still sync (#1512) | **Merged upstream** as [#1512](https://github.com/dashpay/rust-dashcore/pull/1512); drops at the next repin |
| `5e1287dc` | dash-spv: look at the mempool again when the wallets change (#1516) | [#1516](https://github.com/dashpay/rust-dashcore/pull/1516) closed: not worth its size, as the cases settle once the transaction is mined |
| `84f72850` | key-wallet: dismissed transactions stay out until settled (#1518) | [#1518](https://github.com/dashpay/rust-dashcore/pull/1518) closed: hiding an abandoned transaction that peers still relay was judged less safe than what `dev` does. #1548 is named as the better fix for a swept loser that is delivered again |
| `cd1e5a31` (+ `ea62f2db` test signing follow-up) | key-wallet: credit again a swept loser's coins only it spent (#1519) | **Merged upstream** as [#1519](https://github.com/dashpay/rust-dashcore/pull/1519); drops at the next repin |
| `1d95b545` | key-wallet-manager: keep a conflict for its ChainLock (#1520) | [#1520](https://github.com/dashpay/rust-dashcore/pull/1520) closed as too large. Its core case is still open on `dev` and fits a smaller PR |
| `180e8469`, `2b94b577` | key-wallet-manager: report dismissal changes for persistence (#1522) | [#1522](https://github.com/dashpay/rust-dashcore/pull/1522) closed, as it stores the dismissals of #1518 |
| `17411101`, `098ce7b1`, `4b1428ec`, `153277dc`, `6d86b334` | key-wallet: a pending spend needs its owner's signature (#1523), plus its unsigned-claim follow-ups and tests | [#1523](https://github.com/dashpay/rust-dashcore/pull/1523) and [#1416](https://github.com/dashpay/rust-dashcore/pull/1416), which it sat on, closed by design: key-wallet does not check input scripts, and a pending spend that never settles expires instead |
| [`8cc45924`](https://github.com/PastaPastaPasta/rust-dashcore/commit/8cc4592432336afc0f948048d5f163c7a7cdfe33), [`ee262c06`](https://github.com/PastaPastaPasta/rust-dashcore/commit/ee262c069760590da936140e06da3a6132fcac01) | dash-spv reports each verified batch as it fills missing history before the cached filters when an older wallet joins. Desktop opts in through Settings. | Desktop integration only. Carry this change until upstream supports filter retention. |
| [`1506adf6`](https://github.com/PastaPastaPasta/rust-dashcore/commit/1506adf66d1d61c400b70d074bf9aaaa68ad9ba1) | key-wallet: hash a transaction only for accounts that need it (#1707), adapted to the locks this fork keeps for each transaction | Open PR [#1707](https://github.com/dashpay/rust-dashcore/pull/1707) |
| [`630c6936`](https://github.com/PastaPastaPasta/rust-dashcore/commit/630c69367af2eb6957c97598fb335ccfb34fb45a) | dash-spv: a report for a block that was applied for an earlier filter scan, or once more on the wallet's wish, ends no wait of the running scan. Covers #1601 | Open PR [#1713](https://github.com/dashpay/rust-dashcore/pull/1713), the version for `dev` |
| [`01c0726b`](https://github.com/PastaPastaPasta/rust-dashcore/commit/01c0726bf52d008884f3288f6cf2fa1d5d4d461f), [`c10b786a`](https://github.com/PastaPastaPasta/rust-dashcore/commit/c10b786a1c8f5e4081ebf8d4ea5ae6dcd9191dd9) | dash-spv: the sync data is saved in ascending order, and a gap in the stored block headers is found when the storage opens (#1545, #1544), both unchanged. Without them, a sync that is cut off can stay stuck | **Merged upstream** as [#1545](https://github.com/dashpay/rust-dashcore/pull/1545) and [#1544](https://github.com/dashpay/rust-dashcore/pull/1544); drop at the next repin |
| [`e54c11e3`](https://github.com/PastaPastaPasta/rust-dashcore/commit/e54c11e3083cfe9edaaf8c1d5b9d0bc3d3ab01a2) | dash-spv: the first filter batch is stored in ascending order. The step of `8cc45924` that saves the lowest filter file before older history is stored below it could otherwise save a file of that batch half filled | Desktop integration only: goes with `8cc45924` |
| [`edb93599`](https://github.com/PastaPastaPasta/rust-dashcore/commit/edb93599519c2a254c776af722c060f5a6c91a14) | key-wallet: derive public child keys without computing an unused public key (#1711) | **Merged upstream** 2026-12-23 as `5bf5966` ([#1711](https://github.com/dashpay/rust-dashcore/pull/1711)); drops at the next pin bump past it |
| `22f5d468` | dash-spv: a merged upstream change, with one argument this fork's header pipeline still takes | drops at the next pin bump past it |

One known gap is deliberately **not** carried by this fork: #1177 item 2
(key-wallet's `truncate_above` restoring ancestor inputs of InstantSend-
locked payments). The desktop guards against it in-tree
(`dw-engine` `withhold.rs`), and per #1177 no upstream PR or issue is opened
from here yet. When the fork next shrinks, that guard stays until key-wallet
takes verified ancestry evidence across the SPV/wallet-manager boundary.

### Why plain upstream does not work today

The engine implements and calls `Signer::approve_inputs`
(`rust/crates/dw-engine/src/platform/lock_inputs.rs`), relies on dismissal
persistence events to keep abandoned sends out across restarts (topics
#1518/#1522, with their platform counterparts in §1), and on the
pending-spend authorization in #1523 not to offer held coins. Upstream `dev`
before `757bcfd1bc` had none of these; `v0.46.1` has none and is on a
diverged line.

### Plan to drop it

The pin moves only with the platform repin (§1), to the rust-dashcore rev
that the chosen platform base pins (#1030). Before the fork can go entirely,
that rev must contain: #1509, #1512, #1519, #1544, #1545 and #1711 (merged), #1602
(scripts/batch certification), #1707, #1713 for late block reports
(`630c69367a`; without it a wallet can be marked as synced past a payment it
has not read), and opt-in filter retention. A smaller PR for #1520's core case
is still to be filed.

Upstream declined the rest by design or for its size: #1516, the dismissals
(#1518, #1522) and the owner check (#1523). For these the app has to move to
upstream's design, or keep the change as a permanent delta. Each merged PR
deletes its row above at the next bump.

## 3. `grovedb-commitment-tree` from a git tag

`rust/crates/dw-engine/Cargo.toml:128` (dev-dependencies only, for the
shielded unshield tests) takes
`{ git = "https://github.com/dashpay/grovedb", tag = "v7.0.0" }`.

`v7.0.0` is a real upstream release (2026-11-24); the tag commit
`5a39eaafe677632273aaac930cfab1712758dd3f` is exactly what `rust/Cargo.lock`
records, and the platform pin itself takes every grovedb crate from the same
tag, so the test dependency matches the shipped tree type for type. This is
not a fork and carries no patches. There is no crates.io alternative:
`grovedb-commitment-tree` is not published there (the published `grovedb`
crate stops at the old 3.1.0 line). Drop plan: keep following the grovedb
tag the platform base pins; switch to a registry version if grovedb starts
publishing 7.x crates.

## 4. `tools/drive-disconnect-fee-probe`

Standalone crate (its own empty `[workspace]`), pinning `drive` and `dpp`
from the platform fork at `ee2ffd000b300522d1b6712082c8fbb361135add`
(`tools/drive-disconnect-fee-probe/Cargo.toml`). The standalone probe manually
meters the Disconnect fee bound. Copy its printed charges into dw-engine's
`disconnect_fee_bound_covers_drives_metered_disable_charge` test after a
repin, and record the revision and charges in the probe's `measured-fees.toml`.
CI checks the `drive` and `dpp` pins against that revision and compares the
recorded charges with the engine test. Update the probe's `Cargo.lock` and
run it with `cargo run --release --locked` when re-metering.

## 5. `tools/trust-spike/{pin,dev}`

Two standalone research crates for the E0-10a trust spike
(`docs/research/dashpay/trust-spike.md`). Not in the Rust workspace, not
built by CI, not shipped. Neither pins a fork:

| Crate | Pin | What it is upstream |
|---|---|---|
| `tools/trust-spike/pin` (`Cargo.toml:13-16`) | `dashpay/platform` rev `bc41f1bc23` | Upstream commit of 2026-10-07 (#5319), an ancestor of `v5.2-dev` — "platform's pin" as it was when the spike ran |
| `tools/trust-spike/pin` (`Cargo.toml:17-20`) | `dashpay/rust-dashcore` rev `40268cc040` | Upstream commit of 2026-10-01, contained in `master` (the `v0.46.x` line), not in the diverged `dev` |
| `tools/trust-spike/dev` (`Cargo.toml:13-16`) | `dashpay/rust-dashcore` rev `c19973abb0` | Upstream `dev` commit of 2026-10-09 (#1110), an ancestor of today's `dev` |

The spike is finished and its report is committed, but the pins are the
reproducibility record for that report's numbers: "pin" and "dev" are the
two arms of the comparison. Keep them frozen. Delete the whole
`tools/trust-spike` directory only together with, or by amending,
`docs/research/dashpay/trust-spike.md`.

## 6. Transitive git sources

`rust/Cargo.lock` contains five `git+` sources that no manifest in this
repository names. They arrive through the two fork pins and leave or change
only when those move:

| Source (locked rev) | Crates in the lock | Notes |
|---|---|---|
| `dashpay/jsonschema-rs` rev `aacc1ab514` | `jsonschema 0.18.0` | Dash's fork of the JSON Schema validator, via platform |
| `dashpay/orchard` tag `dashified-0.14.1` (`38ac9c19a2`) | `orchard 0.14.0` | Dash's fork of Zcash Orchard for the shielded pool, via platform |
| `dashpay/zcash_note_encryption` rev `9f7e93d42c` | `zcash_note_encryption 0.4.1` | Via the orchard fork |
| `dashpay/rs-tenderdash-abci` tag `v2.0.0-dev.2` (`80b946ee9c`) | `tenderdash-abci`, `tenderdash-proto`, `tenderdash-proto-compiler 2.0.0-dev.2` | Via platform/drive |
| `dashpay/rs-bip37-bloom-filter` branch `develop` (locked `352fa2312f`) | `bip37-bloom-filter 0.1.0` | Via rust-dashcore. The upstream manifest names a branch, so our lockfile is the only thing pinning an exact rev — worth an upstream ask to pin by rev or tag |

The `grovedb` tag (§3) also supplies 15 further locked crates
(`grovedb`, `grovedb-merk`, `grovedb-element`, …) through platform.

## 7. What could be dropped right now — checked, nothing

Candidates considered for immediate removal, and why each stays:

- **Platform fork rev `ee2ffd000b`** — not an ancestor of any upstream
  branch or tag; 92 non-merge commits are fork-only. Moving it is a
  funds-path repin (§1 plan), not a tidy-up.
- **rust-dashcore fork rev `22f5d46835`** — same: 25 fork-only commits,
  and it must stay identical to the platform fork's pin. That #1509 merged
  upstream today makes the *next* bump able to drop one topic; it does not
  make today's rev replaceable by an upstream rev with identical content
  (the merged squash also adds the early sighash-signer refusal the fork
  lacks — a behaviour change to take in the repin, with tests).
- **`grovedb` tag `v7.0.0`** — already the upstream release tag, byte-equal
  with the platform pin; no crates.io 7.x exists to switch to.
- **`tools/drive-disconnect-fee-probe`** — the source of the measured charges
  in the dw-engine Disconnect fee-bound test (§4).
- **`tools/trust-spike`** — finished but load-bearing as the research
  report's reproducibility record; its pins are upstream revs, not forks (§5).
- **Repeated rust-dashcore pins in `dw-compat`, `dw-message`, `dw-uri`** —
  could be spelled `workspace = true` with per-crate features, keeping the
  identical rev. That is manifest cosmetics on funds-path crates, not a
  dropped patch; do it inside the next repin, where the rev changes anyway
  and the full build runs.

## 8. Maintenance rule

When a repin lands, update this file in the same PR: delete the topics the
new base contains, re-run the inventory commands at the top, and refresh the
"closest upstream" numbers. When a new fork topic is added to either
integration branch, add its row here — including, especially, "not filed
upstream" where that is the truth.

## Appendix A: platform fork commits past `v5.2-dev`

The 92 non-merge commits in `v5.2-dev..ee2ffd000b` (current upstream
`v5.2-dev`, 2026-12-22), grouped by the §1 topics. Merge commits and the
upstream commits the integration branch merged in (`v5.1.0`, `v5.1.1`,
`v5.2-dev@646273dd29`) are not listed. Subjects are upstream-style one-liners
and state each commit's reason.

Shielded token sends using the Desktop vault and dispatch journal:

- `1360dfe68d` feat(platform-wallet): dispatch shielded token transfers with vault-held keys

Export `AssetLockBuildAmount` (#5784, open):

- `e3371ee509` fix(platform-wallet): export AssetLockBuildAmount

Persist coins a block re-scan credits (#5792, open):

- `bcb17a4007` fix(platform-wallet-storage): restore UTXOs into the account that derives them
- `ea1d6e46cd` fix(platform-wallet-storage): look for stored addresses past every funds pool
- `fc2568b0c4` docs(platform-wallet-storage): describe derivation-based placement for orphaned owners
- `b55854fe49` fix(platform-wallet-storage): carry every stored used address through discovery
- `670bc99359` test(platform-wallet-storage): count a refill both reporters refuse once
- `afdad71ec7` fix(platform-wallet-storage): leave used addresses alone without a funds account
- `f81e08ee70` fix(platform-wallet-storage): mark spent addresses a live coin's refill derives
- `8e299c6dfe` fix(platform-wallet-storage): end the marking rounds only at a true fixed point
- `b1378f73a1` fix(platform-wallet-storage): place held coins when a gap refill cannot run
- `f695ad13cb` docs(platform-wallet-storage): say where a held coin goes after a refused refill
- `7ba0044045` fix(platform-wallet-storage): offer every coin again after discovery
- `3b5fe74c74` test(platform-wallet-storage): one test per contact-overlap variant
- `a02eb40f38` docs(platform-wallet-storage): say why the key-less placement can't fail
- `28fb7e8c2d` fix(platform-wallet-storage): bound every refill the final restore would run
- `907a5d2bad` docs(platform-wallet-storage): say the orphaned-owner fallback follows a bounded search
- `5c51123928` fix(platform-wallet): persist coins a block's re-scan credits
- `b5e26ff1fe` test(platform-wallet-storage): re-scanned CoinJoin coins reload and replay once
- `9ddece56b9` test(platform-wallet): re-scan tests that hold with and without rust-dashcore#1326
- `3728b9d0f3` test(platform-wallet): reach the far coin by re-scanning an earlier block
- `9d7cfc5d3a` fix(platform-wallet): store a re-scan's coins only where no row exists
- `8cd39ddb0c` test(platform-wallet-storage): state the re-scan cases as outcomes after a restart
- `dcd11a7a02` test(platform-wallet): cover a re-scan coin in the verdict merge and in one store apply
- `cdd071029b` test(platform-wallet-storage): check each re-scan case's restart outcome first
- `4b14400619` test(platform-wallet-storage): state the one-apply re-scan test as one changeset
- `dbcc1ee09f` fix(platform-wallet-storage): fill a re-scan coin spent when a stored transaction spends it
- `bed09ba7a1` test(platform-wallet-storage): pin the re-scan fill's spender check in one apply and after a delete
- `d810560213` fix(integration): build #5792 against the pinned key-wallet API

rust-dashcore dev bump (#5951, merged upstream; fork pin bumps past it are
integration-only):

- `4c34bde861` chore: bump rust-dashcore to dev f0ddfd45
- `9c2c4cd59d` fix(platform-wallet): adapt provider pool queries when upgrading key-wallet

One live shielded store per file (#6257 → #6642, open):

- `08e6060b3f` fix(platform-wallet)!: allow one live shielded store per file
- `403dc17796` fix(platform-wallet): create the shielded store lock owner-only

Fund platform addresses from a shielded lock's remainder (#6258 → #6644,
merged upstream 2026-12-07):

- `51a79be059` feat(platform-wallet): fund platform addresses from a shielded lock's remaining value
- `295d718116` fix(platform-wallet): keep wallet-drain locks out of the shielded remainder path

Verified InstantSend locks (#6259, open), plus its integration tests:

- `3f1f4c40fd` fix(platform-wallet-storage): restore only InstantSend locks stored as verified
- `c064ecf0dc` test(platform-wallet-storage): an unvalidated InstantSend lock never becomes final
- `0545bcc9c2` test(platform-wallet-storage): assert why an unvalidated lock stays out
- `9d9e6dbcbb` test(platform-wallet-storage): name the delivery orders for clippy

Sync-pass removal fence (#6260, open):

- `a11f853d73` fix(platform-wallet): keep a sync pass off wallets removed, re-keyed or cleared after its list
- `4eaac1195d` fix(platform-wallet): fence sync passes per subwallet, not per wallet
- `153632e3bd` fix(platform-wallet): read a pass's removals once at the hand-off

Rotated DashPay contact pool (#6264, open):

- `fe5b9da942` fix(platform-wallet-storage): retire a rotated DashPay contact's old pool so the contact stays payable
- `bf0a21c98b` fix(platform-wallet-storage): keep a rotated contact's old addresses the contact's
- `3990aecd97` test(platform-wallet-storage): cover spent, mixed and rotate-back retired-pool cases
- `ed1eba509e` chore(platform-wallet-storage): number the retired-pool migration V024 after V023
- `7c9ead8566` test(platform-wallet-storage): build pre-V024 rotation fixtures by migration target
- `2084f6f769` fix(integration): build #6264 against the pinned key-wallet API

Shielded dispatch hook (#6265, open; #6266, open; #6271, open), plus its
integration test:

- `0d5b6e6aee` feat(platform-wallet): let a host see and refuse each shielded note spend before its broadcast
- `6686a97fb1` test(platform-wallet): cover a dispatch hook overlapped, dropped or unretirable
- `6d9964905f` feat(platform-wallet): ask the dispatch hook to admit each shielded re-broadcast
- `5c55795817` feat(platform-wallet): spend shielded notes with a caller-held keyset
- `5e23589756` test(integration): read #6265's durable records through a file view

Forward dismissal and sweep calls (#6269, open), including the
rust-dashcore pin bumps inside that topic branch:

- `4813834146` build(deps): pin rust-dashcore to aa0642e539
- `37b51d4426` fix(platform-wallet): forward the dismissal and sweep calls
- `3bca4b57e5` build(deps): pin rust-dashcore to 41cd11a7dc
- `7ed1543c45` fix(platform-wallet): forward the dismissal change calls
- `9d6ab972cc` test(platform-wallet): sign pending spends of held coins

Release the wallet's store on shutdown (#6270 → #6645, open):

- `82f9df97be` fix(platform-wallet): release the wallet's store on shutdown

Persist dismissed transactions (#6293, open) and restore dismissals on load
(#6302, open):

- `4782e987a1` feat(platform-wallet-storage): persist the wallet's dismissed transactions
- `8d6fef56dc` fix(platform-wallet): store key-wallet's dismissals and restore them on load

Shielded pass evidence (**not filed upstream**):

- `a8f434b83a` feat(platform-wallet): expose each shielded pass's anchor evidence to the host
- `7afb1971c0` feat(platform-wallet): judge a host's heightless held spends on the pass's tree bounds

Keep a coin a block spent from coming back (**not filed upstream**):

- `df00fefcb0` feat(platform-wallet): capture block spends of wallet-held coins
- `90931b1711` feat(platform-wallet-storage): keep a coin a block spent from coming back
- `79c5e91380` test(platform-wallet-storage): pin a stored truncation round and every captured row
- `e5e1027431` fix(platform-wallet): replay post-truncation block spends in the truncation's round
- `73f9ac5ff6` feat(platform-wallet): capture block spends in the forwarded conflict sweep
- `e5e317cfa9` test(platform-wallet-storage): pin a stale block spend row's coin coming back across a restart
- `f01df4eaf5` fix(platform-wallet-storage): keep an already spent coin's spender when a found block spend is recorded
- `ab58437a1f` refactor(platform-wallet): keep the block spend buffer behind its helpers
- `2519b5c6aa` test(platform-wallet-storage): store two truncations and a late event in one drain

Integration-only (nothing to file; they assemble the topics above):

- `c2bce5e157` chore(deps): pin rust-dashcore to the dashwallet-desktop integration head aa0642e539
- `8dbae38ea9` fix(integration): keep one copy of the shared wallet test helper
- `482b057011` fix(integration): renumber the block-spend migration to V025
- `81e0161f40` chore(platform-wallet-storage): renumber core_dismissed_txids to V026
- `b36e448137` fix(integration): sign the block-spend test fixtures the pinned rust-dashcore now requires
- `2754352923` fix(integration): pin rust-dashcore to the integration head carrying the pending-spend authorization fix
- `7f0a1b0c37` test(platform-wallet): fit int-7's tests to v5.1's bind, admission and store lock
- `45917cead2` build: lock the desktop integration dependency graph
- `f91a62bdb2` build: pin the wallet integration just before ChildIndex
- `37bdcbe91f` build: pin desktop SPV with opt-in filter retention
- `22720f205a` build: pin SPV with out-of-order filter verification progress
- `e11c3337df` test(platform-wallet): make the tests compile again after a merge
- `6b929f18aa` test(platform-wallet): expect what key-wallet does at this pin
- `e790033994` test(platform-wallet): expect one entry for each shielded receipt
- `fba1ead823` build: pin rust-dashcore with two sync fixes
- `f78c46554c` build: pin rust-dashcore with the fixed save order
- `5e4fde868b` chore(deps): pin rust-dashcore with faster public key derivation

Shielded identity create keys:
- `ee2ffd000b` fix(platform-wallet): don't take another create's identity for a shielded one

Funding key pools on load (fork PR #2, not filed upstream):
- `475525a6f0` fix(platform-wallet-storage): restore asset-lock funding key pools on load

Shielded receipt reconstruction (#6886):
- `5c86e7d5fc` fix(platform-wallet): keep shielded receipts separate from sends in the same scan

