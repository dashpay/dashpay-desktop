# Forked, git-pinned and patched dependencies

This file is the one place that lists every dependency this repository builds
from a fork, a git revision or a patch: what is pinned and where, what each
fork carries beyond upstream, whether upstream has taken it, and what has to
happen for the pin to go. The aim is to stay close to the latest upstream
and carry as few patches as possible.

Last full check: 2026-12-31, with the move to Platform `v5.2-dev` and
rust-dashcore 0.48. Re-run the inventory before trusting it:

```sh
git grep -n 'git =' -- '*.toml'                       # direct git pins
git grep -n '^\[patch' -- '*.toml'                    # Cargo [patch] sections
git grep -n 'patchedDependencies\|pnpm.patches' -- '*.json' '*.yaml'
grep -o 'source = "git+[^"]*"' rust/Cargo.lock | sort -u   # incl. transitive
```

## Summary

| Dependency | Pin | Upstream it contains | Fork-only work | Drop plan |
|---|---|---|---|---|
| 8 crates of `dashpay/platform` | `PastaPastaPasta/platform` branch `desktop/v5.2-9`, rev `e4d06b68ea` | `v5.2-dev` at `e94e455829` (2026-12-31) | 17 topics, plus the rust-dashcore pin (§1) | File or merge each topic, then pin `v5.2-dev` or its release |
| 5 crates of `dashpay/rust-dashcore` (+ repeats in 3 crates) | `PastaPastaPasta/rust-dashcore` branch `desktop/0.48`, rev `5bfa4d7479` | `dev` at `608b3a395e` (version `0.48.0`, not tagged) | 6 topics (§2) | Merge #1602 and #1768, settle the other four |
| `grovedb-commitment-tree` (dev-dependency) | `dashpay/grovedb` tag `v7.1.0` | The tag Platform pins too | None, not a fork | Follow Platform's grovedb pin (§3) |
| `tools/drive-disconnect-fee-probe` | The app's Platform pin | Same as the app | None of its own | Manual tool with a CI pin check (§4) |
| `tools/trust-spike/pin` and `tools/trust-spike/dev` | upstream platform `bc41f1bc23`, upstream rust-dashcore `40268cc040` and `c19973abb0` | Plain upstream commits | None, no forks | Frozen research probes (§5) |
| 4 transitive git sources in `rust/Cargo.lock` | Through the two pins | Upstream `dashpay/*` repositories | None of ours | They follow the two pins (§6) |

There are no Cargo `[patch]` sections and no pnpm patches in the tree.

## 1. Fork of `dashpay/platform`

`rust/Cargo.toml` takes `platform-wallet`, `platform-wallet-storage`,
`dash-sdk`, `dpp`, `dash-context-provider`, `drive`,
`rs-sdk-trusted-context-provider` and `platform-encryption` at rev
`e4d06b68ea525dae1e7b8cbf672616d405651259`. None of them is published on
crates.io in this form. The branch is `v5.2-dev` with the
topics on top, so `git log e94e455829..e4d06b68ea` is the whole difference:

| Topic | Commit | Upstream status |
|---|---|---|
| Build against rust-dashcore 0.48 | `7e8853ddbb` | Open PR [#8194](https://github.com/dashpay/platform/pull/8194) |
| Keep the transactions a wallet dismissed | `5bf81e6155`, `830e248f7d`, `0691887481` | [#6269](https://github.com/dashpay/platform/pull/6269), [#6293](https://github.com/dashpay/platform/pull/6293) and [#6302](https://github.com/dashpay/platform/pull/6302) closed unmerged. Goes with the dismissals in §2 |
| Report each completed Shielded pass's anchor evidence to the host | `499bf139e1` | Not filed |
| Record block spends, so that a coin a block spent stays spent | `edbdb85877`, `c01fb50334`, `3e1791659c` | Not filed |
| Keep the spent mark of a coin a block credits again, and read a payment as locked by the lock stored for it | `921c31dd05`, `7b348b9a8f` | Not filed. Rest of [#5792](https://github.com/dashpay/platform/pull/5792), of which [#6847](https://github.com/dashpay/platform/pull/6847) merged the larger part |
| Spend Shielded tokens with a caller-held keyset | `053a9b1946` | Open PR [#8176](https://github.com/dashpay/platform/pull/8176) |
| Tests of the last fork for behaviour upstream has too | `8e97c1a0b7` | Not filed |
| Add a deleted wallet again in the same session | `eeac7d3817` | Open PR [#8197](https://github.com/dashpay/platform/pull/8197) |
| Ignore a stored InstantSend lock that names another transaction | `222aad34bb` | Not filed |
| Let a host spend coins it picked before they are final | `a9b4665eab` | To be filed |
| Let a host that journals its Shielded spends judge the pending ones | `0a5913350f` | To be filed |
| Bind the seed of a regtest or devnet wallet read back from the store | `cd90ae707d` | Not filed |
| Let a host resume the asset locks an earlier process left without a proof | `07c5a70e1f` | To be filed. The app has rules of its own for what may be sent again |
| Let a host decide when a Platform operation of this run is sent again | `224c87c5cb` | To be filed with the topic above, for the same reason |
| Record the P2PQKH addresses a host derived | `70f765f8a6` | To be filed |
| Say which asset locks give their funding key back | `e8f2a629ee`, `894ef4848e`, `c588f970bd` | To be filed |
| Let a host keep event writes out while it takes a transaction out of the wallet and the store | `e4d06b68ea` | To be filed |
| Take rust-dashcore from the desktop branch | `440e078759`, `f53ba8ab8f`, `30c3af8bfe` | Integration only |

The storage topics keep three tables of their own: `core_block_spends`,
`core_block_spends_migrated` and `core_dismissed_txids`. The library creates
them at every open and gives them no migration number, so upstream's numbers
stay upstream's.

Run Platform's tests with `cargo nextest run`, as its CI does. Under plain
`cargo test` some `platform-wallet` tests fail through state they share in one
process.

### What the library sends by itself

A new upstream version can bring a loop that sends a stored transaction or
state transition without a call from the app. Go through this list with every
pin: `git grep -nE 'start_sync_loop|spawn\(' packages/rs-platform-wallet/src`
finds what runs by itself, `git grep -nE '\.send\(&|broadcast'` what sends.

| What | Who decides in this app |
|---|---|
| Asset locks an earlier process left without a proof (`manager/asset_lock_catch_up.rs`) | The app: off through `set_host_resumes_asset_locks`. `platform/lease/resume.rs` sends them |
| The retry of a resume that found no connection (`resume_when_transport_ready`) | The app: `await_asset_lock_resume` ends it with the attempt |
| Unconfirmed Core payments at a load (`manager/load.rs`, `pending_resends`) | Off: the SQLite store hands it none. `tx_actions.rs` sends them |
| Shielded spends without a result (`redrive_pending_spends`) | The app: the dispatch hook admits each one |
| Moves from an identity into Shielded without a result (`redrive_pending_identity_shields`) | Never happens: the app makes none |
| Platform operations of this run without a result (`manager/pending_operations.rs`) | The app: off through `set_host_resends_pending_operations`; the library only looks for the outcome, and a resume of the same lock sends the same bytes. It never gives up by itself and refuses every other registration meanwhile, so `platform/registration_sent.rs` does: a refused one at once, one without an answer after two minutes. After a restart the list is gone, as it is kept in memory |
| Core transactions sent in this run (dash-spv, every ten minutes for a day) | The app: it starts a new client when a payment is given up |

## 2. Fork of `dashpay/rust-dashcore`

Rev `5bfa4d7479979b7ac8d621087d0f05447e955672` is named in `rust/Cargo.toml`
(`dashcore`, `key-wallet`, `key-wallet-manager`, `dash-spv`, `dashcore-rpc`)
and in the manifests of `dw-compat`, `dw-message` and `dw-uri`, so that each
takes its own feature set. The Platform branch pins the same rev: a second
source would put every dashcore type in the graph twice.

The branch is a merge of upstream's `dev` into our topics.
`git diff 608b3a395e..5bfa4d7479` is the whole difference:

| Topic | Upstream status |
|---|---|
| dash-spv: certify a wallet only over scripts its batch tested | [#1511](https://github.com/dashpay/rust-dashcore/pull/1511) closed. Open PR [#1602](https://github.com/dashpay/rust-dashcore/pull/1602) covers it |
| dash-spv: optionally keep the filters for an older scan | Open PR [#1768](https://github.com/dashpay/rust-dashcore/pull/1768) |
| dash-spv: look at the mempool again when the wallets change | [#1516](https://github.com/dashpay/rust-dashcore/pull/1516) closed: not worth its size |
| key-wallet: dismissed transactions stay out until settled, and are reported for persistence | [#1518](https://github.com/dashpay/rust-dashcore/pull/1518) and [#1522](https://github.com/dashpay/rust-dashcore/pull/1522) closed: judged less safe than what `dev` does |
| key-wallet-manager: keep a conflict for its ChainLock | [#1520](https://github.com/dashpay/rust-dashcore/pull/1520) closed as too large |
| key-wallet: a pending spend needs its owner's signature | [#1523](https://github.com/dashpay/rust-dashcore/pull/1523) closed by design. Behind the feature `signed-pending-spends`, which `rust/Cargo.toml` turns on; upstream's own tests run without it |

For the four closed topics the app either moves to upstream's design or keeps
the change. That is decided topic by topic after this move.

## 3. `grovedb-commitment-tree` from a git tag

`rust/crates/dw-engine/Cargo.toml` (dev-dependencies only, for the Shielded
unshield tests) takes `{ git = "https://github.com/dashpay/grovedb", tag =
"v7.1.0" }`, the tag Platform takes every grovedb crate from. It is not a fork
and carries no patches. The crate is not on crates.io.

## 4. `tools/drive-disconnect-fee-probe`

Standalone crate (its own empty `[workspace]`), pinning `drive` and `dpp` at
the app's Platform rev. It meters the charges behind the Disconnect fee bound.
After each move of the pin, run it with `cargo run --release --locked`, copy
the printed charges into dw-engine's
`disconnect_fee_bound_covers_drives_metered_disable_charge` test and record
them with the revision in `measured-fees.toml`. CI compares the pins and the
charges. Copy `rust/Cargo.lock` over the probe's before building, so that it
measures with the versions the app ships.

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

`rust/Cargo.lock` has four `git+` sources that no manifest here names. They
arrive through the two pins and change only when those move:

| Source (locked rev) | Crates in the lock | Notes |
|---|---|---|
| `dashpay/orchard` tag `dashified-0.14.1` (`38ac9c19a2`) | `orchard 0.14.0` | Dash's fork of Zcash Orchard for the Shielded pool, via platform |
| `dashpay/zcash_note_encryption` rev `9f7e93d42c` | `zcash_note_encryption 0.4.1` | Via the orchard fork |
| `dashpay/rs-tenderdash-abci` tag `v3.0.0-dev.1` (`314fd64f59`) | `tenderdash-abci`, `tenderdash-proto`, `tenderdash-proto-compiler 3.0.0-dev.1` | Via platform |
| `dashpay/rs-bip37-bloom-filter` branch `develop` (locked `352fa2312f`) | `bip37-bloom-filter 0.1.0` | Via rust-dashcore. The upstream manifest names a branch, so our lockfile alone fixes the revision |

The `grovedb` tag (§3) supplies the other locked grovedb crates through
platform.

## 7. Maintenance rule

- A pin moves in a pull request of its own that updates this file: delete the
  topics the new base contains and refresh the revisions.
- Each new pin gets a new branch or a new commit. A branch a released version
  points at is never rewritten or deleted.
- A new topic gets its row here on the day it enters a branch, including "not
  filed" where that is the truth, and its upstream pull request within the
  same week. A topic without one is the way the last pins grew to 92 commits.
