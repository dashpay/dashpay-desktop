# Continuous integration (GitHub Actions)

DEC-13 and roadmap task T-03. `main` is pushed to
[`dashpay/dashpay-desktop`](https://github.com/dashpay/dashpay-desktop), which is
public, so the hosted Linux, macOS and Windows runners cost nothing, but the whole organization shares 20 hosted jobs
at a time (5 on macOS); the small jobs run on our own runners instead (see "Runners"). No workflow needs a secret, and every
job's `GITHUB_TOKEN` is read-only (`contents: read`) except release publishing and the jobs that open the
failure issues (`issues: write`: the nightly's and `ios-testflight.yml`'s `report`, `npm-audit.yml`, `main-result.yml`, `phone-candidate.yml`,
`macos-start.yml` and `ios-testflight-again.yml`). Four jobs may repeat a run whose job GitHub dropped (`actions: write`: `again` in
`ios-testflight.yml`, in `release.yml`, in `macos-start.yml` and in `ios-testflight-again.yml`).

| Workflow | Triggers | What it runs |
|---|---|---|
| [`ci.yml`](../.github/workflows/ci.yml) | pull requests: opened, pushed, reopened, marked ready for review (fast Linux checks only, and none on a draft: see "Pull request checks" and "Drafts"); push to `main` (a small suite, or the full one: see "Main"), a schedule, and manual | Linux T0 (`lint`, `rust-linux`, `desktop-renderer`), Chromium UI tests (Playwright, axe; not on pull requests), `e2e-tauri-linux` |
| [`ui.yml`](../.github/workflows/ui.yml) | pull requests: opened, pushed, reopened, marked ready for review | the Chromium UI tests when the changed files need them, never on a draft (see "Drafts") |
| [`base-change.yml`](../.github/workflows/base-change.yml) | a pull request's base branch changes | blocks the merge until a push tests the new base (see "Changing the base branch") |
| [`nightly.yml`](../.github/workflows/nightly.yml) | 05:17 UTC daily (default branch only), manual | T1 regtest suites; MG-04b/mix-shield/invite-create release checks; the Platform fee bounds (#2687); fuzzing (H-02); kill -9 matrix (H-03) and the shielded prover warm-up; Playwright WebKit + visual baselines + fixture guard negative control; the real app against dashd (onboarding, Settings, Tools); 3-OS deep links; macOS and Windows engine suites |
| [`npm-audit.yml`](../.github/workflows/npm-audit.yml) | 05:41 UTC daily (default branch only), manual | `pnpm audit` of `apps/desktop` (`ci/github/npm-audit.sh`): red, with an issue, for an advisory from "high" up in a package the app ships; it lists the others. No pull request and no release waits for it |
| [`linux-smoke.yml`](../.github/workflows/linux-smoke.yml), [`macos-qa.yml`](../.github/workflows/macos-qa.yml), [`rc-smoke.yml`](../.github/workflows/rc-smoke.yml) | manual, or `ci/release/ship.sh` | the app of a published release, or of a tag's build before it is signed, installed and driven on testnet on Linux, macOS and Windows (macOS on Apple silicon, or by hand with `mac=intel` on an Intel Mac, a run that no release gate counts); also the update from an older version, before the new one is Latest with a stand-in for github.com. A version becomes Latest only when all of these passed; one of the two update tests may still wait for a machine then ([`STABLE-SIGNING.md`](release/STABLE-SIGNING.md)) |
| [`macos-start.yml`](../.github/workflows/macos-start.yml) | a release candidate's `release.yml` run finishing, manual; always runs from `main` | opens the published app on an Intel and an Apple silicon Mac, up to Welcome, with `macos-qa.yml` (`only=welcome`), and opens, updates or closes the issue "Nightly failure: a candidate's start on macOS". No candidate is held by it |
| [`main-result.yml`](../.github/workflows/main-result.yml) | a `ci.yml` or `release.yml` run on `main` finishing | opens, updates or closes the red-main issue (see "A red main is a stop") |
| [`release.yml`](../.github/workflows/release.yml) | release tags `v*`, 02:47 UTC daily, manual; path-gated `script-tests` on pull requests | unsigned/signed desktop and mobile release bundles, SBOMs, SHA256SUMS, and release script tests |
| [`notes.yml`](../.github/workflows/notes.yml) | pull requests that change `docs/release/*-notes.md` or `signing-identities.json` | the size, stable wording and page layout of the release notes (`ci/github/release-notes-test.sh`), and what TestFlight's testers read of them, in seconds on the light pool. `release.yml` runs the same script with the release scripts' tests |
| [`phone-ui.yml`](../.github/workflows/phone-ui.yml) | called by `ci.yml` (`main` and dispatches) and `nightly.yml`; manual | the phone layout's Playwright suite, in shards (see "The phone app") |
| [`ios-testflight.yml`](../.github/workflows/ios-testflight.yml) | `release.yml` starting on a release tag `vX.Y.Z` or `vX.Y.Z-rc.N`, manual (a dry run by default); always runs from `main` | builds, signs and uploads the iOS app and hands it to the TestFlight testers ([`MOBILE-CANDIDATES.md`](release/MOBILE-CANDIDATES.md#testflight)) |
| [`ios-testflight-again.yml`](../.github/workflows/ios-testflight-again.yml) | started by `ios-testflight.yml`, by `macos-start.yml` and by a release tag's run of `release.yml` | repeats a job of that run that GitHub dropped because it had no free machine, up to five attempts. A job that ran is never repeated, nor an attempt that published |
| [`ios-testflight-testers.yml`](../.github/workflows/ios-testflight-testers.yml) | manual | hands a build that App Store Connect already has to the TestFlight testers, or only reads how many installed the app (`only_read`) |
| [`phone-candidate.yml`](../.github/workflows/phone-candidate.yml) | a release candidate's `release.yml` run finishing | opens, updates or closes the issue for a candidate that lost a phone app |

Every action a workflow uses directly is pinned to a commit SHA (the tag is in a comment).

A new push to a branch or a pull request cancels that ref's running CI, and a new nightly dispatch on a branch cancels
that branch's running nightly. On `main`, tags and `chore/nightly-*` branches a nightly run waits for a running one of the same commit instead (GitHub keeps one
waiting and cancels it for a newer one), and one whose commit already passed is skipped (see "`nightly.yml`"). On `main` nothing is cancelled: each push has a concurrency group of its own, so every
merge gets a result. The scheduled and dispatched runs have their own groups (the event
is part of the group), so a merge never waits on them, and a re-run of an older run gets its own group. `main-result.yml` counts a cancelled `main` run that had
already failed a job as red. `release.yml` no longer runs on `main` pushes; its scheduled and dispatched runs on
`main` share one group that never cancels a running run.
A merge that changes only docs (`docs/`, and `*.md` outside `rust/`, except the docs tests read) starts no CI
run. Every `run` step uses bash with `pipefail` (Git Bash on
Windows) unless it names another shell. Checkouts do not keep the job token (`persist-credentials: false`).

**Triggers.** A branch is checked once, through its pull request; branch pushes start no run. A pull
request runs at most the phone app's checks ("The phone app") and the Linux checks: `lint`, `rust-linux` (only the changed packages' tests: below),
`desktop-renderer` in `ci.yml` and `ui-playwright` (Chromium) in `ui.yml`, picked by its changed files (`ci/github/pr-jobs.sh`, below), `notes` in `notes.yml` when it changes the release notes, and `script-tests` and `decide` in `release.yml` only when it changes
`release.yml`, `ci/`, `packaging/` or `rust/crates/dw-app/tauri.conf.json` (pull requests run `release-publish-test.sh` with `DW_TEST_FAST=1`, skipping the exhaustive retired-`continuous` fault matrix; daily/tag runs still run the full matrix). These three `ci.yml` jobs,
`changes` and `ui.yml`'s `ui-playwright` are the required CI checks on `main`, beside the statuses `Funds review gate` and `drain-batch` ("Funds review gate"). Pushes to `main` (not docs-only) run the small or the full `ci.yml` suite (see "Main"). The hosted macOS and Windows engine suites, 3-OS deep-link tests, Playwright WebKit, and Chromium visual baselines run daily in `nightly.yml` (05:17 UTC, staggered after `release.yml`'s 02:47 UTC run) and on manual dispatch, freeing the 5-concurrent macOS runner pool during the workday. The release bundles build on a release tag, on the 02:47 UTC daily schedule (builds, never publishes) and on a
dispatch, not on each merge. A release tag's run never waits for the macOS runners behind a scheduled build:
it cancels any unfinished scheduled `release.yml` run and dispatch on `main`, and a scheduled run (or dispatch on
`main`) that starts while a tag's run is unfinished skips its build jobs and ends green. To run everything for a branch before it
merges: `gh workflow run ci.yml --ref <branch>`, `gh workflow run nightly.yml --ref <branch>`, and `gh workflow run release.yml --ref <branch>`.

**Main.** Pull requests skip most Playwright runs and often test only the packages they change, so `main` needs the
full suite, but not on every merge: 31 merges a day used to replace each other's pending runs, and `main` once went
seven hours without a result (2026-12-21). So `ci/github/main-suite.sh` picks, in the `changes` job:

- **full** (all of `rust-linux` on the whole workspace, `lint`, `desktop-renderer`, 4-shard Chromium Playwright and
  `e2e-tauri-linux`): the first merge at least eight hours after the last full run on `main` started, and a dispatch
  (`gh workflow run ci.yml --ref <branch or tag>`), always;
- **small** (`lint`, whose clippy compiles every package with its tests, and `desktop-renderer`): every other merge.

Merges set the pace because GitHub starts this repository's scheduled runs 4 to 15 hours late. The four-hourly
schedule covers a commit that no merge follows: it runs the full suite unless one started in the last eight hours or
the commit already passed it, and then it runs nothing, on a light runner. It is due more often than the full suite so
that a late start costs less. If the runs cannot be read, the full suite runs. A dispatched
run does not reset the eight hours, because `main-result.yml` does not report it, and neither does a full run that
failed: the merge that fixes `main` runs the full suite again. Stable signing accepts only a full run of the
candidate's commit (`ci/release/stable-gate.sh`).

The interval was four hours until 2026-12-24. A full run takes about 6.1 runner hours and a small one 0.4 (12-22 and
12-23), and `main` started five or six full runs on a busy day. At eight hours it starts about three, and a break that
only the full suite finds can wait up to eight hours, with the merges of that time in its batch, or longer when no merge
follows and GitHub starts the schedule late.

**Runners.** The jobs that need no Docker, compiler or more than 2 GiB of memory run on `dash-x64-light`, the
organization's pool of single-use self-hosted containers ([`dash-ci-pool`](https://github.com/dashpay/dash-ci-pool)):
"What this pull request changes", the "Rust tests (Linux)" and "UI tests (Playwright, axe)" result jobs, `ui.yml`'s "Does it need the UI tests?",
the merge of the Playwright reports, `base-change.yml`, the funds review gate, `main-result.yml`, `phone-candidate.yml`, `notes.yml`, `npm-audit.yml`, the public settings check and the nightly's report. Their `runs-on` reads the
organization variable `DASH_LIGHT_RUNNER`, with `ubuntu-24.04` as the default.

- To move them all back to hosted runners, for this repository only:
  `gh variable set DASH_LIGHT_RUNNER --repo dashpay/dashpay-desktop --body ubuntu-24.04` (a repository variable
  overrides the organization's; delete it to return to the pool). Jobs already queued for the pool must be cancelled
  and run again.
- A fork's pull request always takes the hosted runner: the expression checks the head repository.
- `linux-smoke.yml` runs on `ubuntu-24.04`, or on the runner that the repository variable `DW_LINUX_SMOKE_RUNNER` names
  (`dash-x64-build` is our pool of single-use VMs). It is only dispatched, and no secret is in its reach. Name only
  single-use machines there: an update test before a release makes the runner trust a certificate and answer as github.com
  until its last step (`ci/update-test/`).
- The three app-test workflows run a downloaded app, so they name no secret, no environment and no write permission, give
  the run's token only to single steps, and no other workflow or action may name `ci/update-test/`
  (`ci/github/workflow-lint.py`, rule 7). The lint reads the workflows and actions, not the scripts they call.
- Every job of the release, signing and publishing workflows, and every job in an environment, with a secret (the admin
  half of `settings-drift.yml`) or with a release write permission, names its GitHub-hosted runner literally, or a
  choice between two hosted labels, both literal, by an input or by another job's output.
- `ci/github/workflow-lint.py` (rule 6) accepts only a known hosted label, such a choice between two of them, a literal matrix map of them, a variable
  with a hosted default (with the fork check in a workflow that runs on `pull_request` or `workflow_call`), or the build
  pool's checked expression (below), and refuses any other `runs-on` and any reusable workflow from another repository. It reads the workflow files only: which
  runners carry a label, and what a variable holds, are settings it cannot see. Nor does it bind a fork, whose pull
  request can edit the workflow files and the check itself; what stops that is the repository's rule that every outside
  contributor's workflow run needs approval.
- The two result jobs have `if: always()`: a skipped required check counts as passed, and a cancelled run must not leave
  one. But a cancelled run that still waits for a machine keeps its replacement from starting: for a hosted runner
  (2026-12-22), and for the light pool when that is busy (12-23 to 12-29: 397 superseded runs, 24 seconds at the median,
  more than a minute in 144, an hour at worst). So rule 6 refuses a hosted label on any job whose `if` lets it run in a cancelled run, except the jobs that
  must be hosted, and on a pull request the two jobs end without a machine once a job they need was cancelled: their
  `timeout-minutes` is then an error on purpose. Such a job leaves no check at all, neither skipped nor green, and a
  missing required check blocks the merge. GitHub calls a job that ran out of time cancelled too, so then the result is missing
  instead of red, beside the job that timed out; re-running the failed jobs brings it back. If every needed job had
  ended and only the result still waited, the replacement waits for it as before. If a run is stuck,
  `gh api -X POST repos/dashpay/dashpay-desktop/actions/runs/<id>/force-cancel` ends it; a plain cancel does not.

**The build pool.** The Rust lint, the Rust library shards, the Tauri renderer and the Android compile run on
`dash-x64-build`, the organization's pool of single-use VMs, while that is the shorter wait, and on `ubuntu-24.04`
otherwise:

- `changes` asks the public status board (`ci/github/build-pool.sh`), and the lint, renderer and Android jobs go the same
  way. The library build asks again for the shards, which start when it is done, often much later. The answer is the pool
  when three runners are idle beyond the jobs already waiting. It is also the pool when that is full, if at least six
  runners are up and it is still the shorter wait: more than 20 jobs, plus 40 for each job that waits per pool runner,
  wait for the organization's 20 hosted Ubuntu runners. The figures come from the runs of 2026-12-25 and 12-26, when these
  jobs waited 5 minutes for the pool at the median and 109 for `ubuntu-24.04`. A board that is down or over ten minutes
  old means hosted.
- A pull request from a fork or a GitHub App's bot account, and a dispatch, always take hosted runners. So does the lint
  on `main`, which saves the cache it restores elsewhere.
- The VMs have Docker and Node but no compiler. `.github/actions/pool-runner` adds one, clang, CMake, rustup (pinned by
  SHA-256) and 8 GB of swap. It also mounts the workspace at the hosted runners' path, so that the Rust cache matches,
  and links `.cargo` where that cache unpacks it. The Android job adds Ubuntu's JDK 17. Ubuntu
  packages are downloaded in every job there, not cached.
- The pool stops a job after 90 minutes, its slowest host takes about four times as long as its fastest, and a workflow
  cannot choose the host. So only short jobs run there. The library build and the integration job stay hosted: compiling
  the workspace alone took up to 41 minutes on the slowest host, after up to 18 to prepare the runner. On `main` the
  library build also saves the Rust cache that hosted jobs restore. The fee bounds stay hosted too, and so does
  Playwright, whose tests time out on a slow host.
- The shards run tests that a hosted runner compiled. That works because both runners are Ubuntu 24.04, the tests are
  run at the path they were compiled at, and no code needs a newer CPU than the pool's oldest: the dependencies in the
  Rust cache, compiled on a hosted runner too, already run there.
- `gh variable set DW_BUILD_POOL --repo dashpay/dashpay-desktop --body off` keeps every new run on hosted runners. A run
  that already chose the pool stays there: if the pool goes down, cancel it and re-run all of its jobs.

**Pull request checks.** Pull requests that are ready for review run the fast checks selected by their changed files, plus
Playwright in the cases listed below. The tauri-driver E2E, Windows engine tests and the rest of the
platform matrix run on `main` and nightly. `ci.yml`'s `changes` job diffs the pull request's merge commit
against its base:

| Changed files | Runs |
|---|---|
| only `docs/`, or `*.md` outside `rust/`, except the documents the Rust tests read (below) and code and config files under `docs/` (`.rs`, `.ts`, `.json`, `.toml`, `.yml`, `.sh`, `.py` and the like) | `changes` only, and the result job |
| only `apps/desktop/` (and docs), except the renderer files the Rust tests read (below) | `changes` and `desktop-renderer` (tokens, tsc, vitest, bundle checks, and dw-protx's `no_operator_signing`) |
| only CI files that no Rust job and no Rust test reads (`ci_only` in `pr-jobs.sh`: the workflows but `ci.yml`, `ci/release/`, the release, signing, phone, funds gate and `main` scripts in `ci/github/`), and the rows above | `changes`, `lint` (which runs the gate's and `main`'s script tests) and `desktop-renderer`; the other scripts' tests run in `release.yml` and `settings-drift.yml`, as before |
| anything else, unknown paths included | `changes`, `lint`, `rust-linux` and `desktop-renderer` |

When every Rust-running file is under `rust/crates/<pkg>/` or `rust/bin/<pkg>/`, or is one of the files listed below, `changes` outputs those
packages, and the ones that read the listed files, as `crates`, and `rust-linux` runs only those packages' unit and integration tests. It still compiles the whole
workspace, because that is the build `main`'s Rust cache holds: `-p <pkg>` resolves other features and compiles Platform's
crates again. It also still runs the doc tests, the Tauri bindings check and the tests that scan other packages' sources (`scans` in
`ci/github/rust-tests.sh`): dw-protx's `no_operator_signing` (MG-01), dw-engine's `engine_only_vault_calls`, `shielded_keyset_in_process`
and `mg04b_release_check`, and dw-app's `phone_reachable_clients_take_the_app_tls` and `facades_are_covered`.
The debug-feature step runs only when `dw-app`, `dwcli` or `dw-engine` is among the packages. Any
other such file (`rust/Cargo.toml`, `Cargo.lock`, the scripts of the Rust jobs, a new file in `ci/`, `scripts/`, `testdata/`, a
deleted package) runs the whole workspace, as `main`, nightly and a dispatch always do. `lint`'s
`clippy --workspace --all-targets` still compiles every package; a dependent package's test that fails on
`main` is fixed forward. Windows-only compile and lint errors show in the nightly's Windows job.

Three more jobs are picked by path, beside the table above:

- `android-check`: a file under `rust/` that is not a test, the CLI (`rust/bin/`) or a fuzz target; `ci/android/`; the
  scripts the job runs; `ci.yml`.
- `ios-check`: Swift, `gen/apple`, the device plugin's `ios/`, the job's scripts, `rust/Cargo.lock`, or a Rust file or
  `Cargo.toml` that names iOS (`target_os = "ios"`, `target_vendor = "apple"`), or did before the change, whichever lines changed.
  Editing `ci.yml` alone does not start it: `gh workflow run ci.yml --ref <branch>` does.
- `phone-ui`: `phone-ui.yml`, `phone-suite.sh` or `playwright.mobile.config.ts`, which nothing else on a pull request would
  try. A change to the renderer or to a phone spec waits for `main`.

**Files the Rust tests read** outside their own package, and the tests that read them:

| Path | Read by | Covered by |
|---|---|---|
| `apps/desktop/src/**/*.ts[x]` | `dw-protx` `tests/no_operator_signing.rs` (no operator-key signing in the UI, MG-01) | the step of that name in `desktop-renderer`; every `rust-linux` run |
| `apps/desktop/src/api/generated/` | `dw-app` `codegen` (bindings are current); `dw-engine` `shielded_keyset_in_process` | `rust-linux` for dw-app; that scan is in every `rust-linux` run |
| `apps/desktop/src/fixture/vectors/` | `dw-app` `history_vectors_tests`, `governance_vectors_tests`, `error/platform.rs`, `api/social/events.rs`; `dw-engine` `notifications_tests`, `requests_tests` | `rust-linux` for both |
| `apps/desktop/src/dashpay/editProfile.ts` | `dw-engine` `platform/avatar_tests.rs` | `rust-linux` for dw-engine |
| `apps/desktop/src/fixture/handlers.ts` | `dw-app` `api/app.rs` (project URL parity) | `rust-linux` for dw-app |
| `apps/desktop/src/i18n/catalog/onboarding.ts` | `dw-vault` `sealed_kinds_tests` (the texts name what a start over loses) | `rust-linux` for dw-vault |
| `docs/design/E0-13-facade-coverage.md` | `dw-app` `coverage` (the table is current) | `rust-linux` for dw-app |
| `docs/contracts/` | `dw-engine`'s contract tests, and vitest | `rust-linux` for dw-engine; `desktop-renderer` |
| `docs/release/*.asc`, `signing-identities.json` | `dw-app` `updates.rs` compiles the release keys in; `dw-update-manifest` checks them | `rust-linux` for both |
| `rust/crates/dw-store-upgrade/data/`, `rust/crates/dw-uri/testdata/app_connect/` | `dw-engine` `store_repair_legacy_tests`, `app_connect_tests` | `rust-linux` for dw-engine and the package that holds them |
| `rust/crates/dw-uri/testdata/link-corpus/` | `dw-fuzz` `seeds.rs` | `rust-linux` for dw-fuzz and dw-uri |
| `rust/crates/dw-update-manifest/testdata/`, `rust/crates/dw-engine/tests/fixtures/mg07/` | `dw-app` `updates_tests`, `governance_vectors_tests` | `rust-linux` for dw-app and the package that holds them |
| `rust/crates/dw-engine/tests/fixtures/main-store-*` | `dw-store-upgrade` `src/tests/restore.rs` | `rust-linux` for dw-store-upgrade and dw-engine |

A new Rust test that reads another path adds it to `readers()` in `ci/github/pr-jobs.sh` and to this table. `pr-jobs-test.sh`,
in `lint`, fails when Rust code names a file outside its package, as one string, that would not run its tests. It does not see
a path put together from several strings.

`ui-playwright` uses a targeted one-shard run for styles, fixture code, screens and changed desktop specs. The targeted
run includes the smoke specs and the changed specs, and uses two shards when four or more desktop specs changed.
Ordinary renderer changes use the one-shard smoke run. The full four-shard run is reserved for the shared harness
(`playwright.config.ts`, `vite.config.ts`, dependencies, shared `e2e/` helpers, the UI and Playwright workflows, the
classifier and selector scripts, or a removed or renamed spec). Phone specs and screenshot baselines do not trigger
this desktop suite. A pull request that changes no UI still runs none. **Restore full per-PR CI on funds paths before RC
(11-30) / 1.0** by setting `FUNDS_FULL_SUITE` (in `ci/github/pr-jobs.sh`) to `"true"`.
The result job, "Rust tests (Linux)", runs on every pull request, last and on a light runner. It fails unless each of
the other required `ci.yml` jobs that the change needs passed, so it is red too when only `changes`, `lint` or
`desktop-renderer` is. "Drafts" says why.
When the Rust jobs don't run, `changes` runs `windows-paths.py`, as `lint` would. A dispatch, or any failure of `changes`, runs
every job; a push to `main` and the schedule run what "Main" says. GitHub counts a skipped required job as passed, and
cancelling a run while `changes` is pending skips the other `ci.yml` jobs, so `changes` ("What this pull request
changes") is itself a required check: cancelled or failed, it blocks the merge.

**Drafts.** Open a pull request as a draft while you still push to it, and mark it ready (`gh pr ready <N>`) when it is
finished. On a draft `ci.yml` runs only `changes` (the workflow lint and the Windows path check) and `ui.yml` no UI
tests: no Rust, renderer, Android, iOS or phone job starts. Marking it ready runs everything the change needs, and so
does every later push. To test a draft, run the checks locally or dispatch them: `gh workflow run ci.yml --ref <branch>`.

GitHub counts a skipped required check as passed, so a draft must not leave all of them skipped: for a moment after
"Ready for review", before the new jobs exist, the pull request could merge untested. So required checks are missing on
a draft, not skipped, and other names stand in their place: "Rust tests wait for Ready for review" for "Rust tests
(Linux)", and "UI tests wait for Ready for review" for "UI tests (Playwright, axe)" if the change needs
those. "Rust tests (Linux)" comes last in a run and wants `changes`, `lint` and `desktop-renderer` too: re-running a draft's old
run, or opening a draft with the same head commit, puts a skipped lint in front of a failed one, but cannot replace that
job's result. A draft's result can therefore never count for a merge. Neither can a dispatch of `ci.yml` on the branch,
whose jobs are called "Rust tests on a branch" and "Playwright on a branch".
Do not open two pull requests with different bases from one head commit: checks belong to the commit, so what passed for
the smaller change counts for the other one too.

**Changing the base branch.** The checks on a pull request tested its merge with the old base, and may have skipped what
only the new one needs. So `base-change.yml` puts a failed commit status called "What this pull request changes" on the
head commit. The required check of that name stays green beside it, and GitHub refuses the merge until both pass. Only a
push clears it: merge the new base in. Editing the pull request, re-running its CI or moving it back to the old base does
not. It should act too when GitHub itself moves a stacked pull request after the branch below it was merged. (Deleting that
branch through the API closes the stacked pull request instead.)

- Until that job has found a runner, the old checks still count.
- Another pull request with the same head commit is blocked too.
- A change made with a workflow's `GITHUB_TOKEN` starts no workflow, so it is not noticed.
- `ci.yml` itself does not run on `edited`: a changed title starts that event too, and the required jobs such a run skips
  would count as passed.

**A red main is a stop.** The full Linux suite runs on `main` about every eight hours and a small one on the other
merges (see "Main"). Cross-OS engine tests (macOS, Windows), 3-OS deep links, Playwright WebKit, and visual baselines run daily in `nightly.yml`.
The release bundles build on tags, at 02:47 UTC and on a dispatch, not per merge, so a green merge does not
mean Release packaged that commit. `main-result.yml` (`ci/github/main-result.sh`) runs when a `ci.yml` push or scheduled run on `main`
finishes, and when a scheduled `release.yml` run or a green release tag's run does (a dispatched run is not reported). A green
tag run at a commit on `main` counts as a green Release run on `main`, since it defers that day's scheduled build; a red
tag run is never reported here. Each red run since a workflow's last green one goes once on one open issue
labelled `nightly-failure` ("Nightly failure: CI on main" or "Nightly failure: Release on main") with its
failed jobs and the pull requests merged since that green run (the batch that broke it); the
next green run closes it. For CI, that is a full run: a small one closes the issue only when nothing but small runs was
red. Main is fixed before anything else merges; the issue says so, and the required
pull request checks do not enforce it. A forward fix on top is fine; a revert is
not required. The issue stays open while a red run is being re-run, or when
that re-run is cancelled. A
cancelled run reports nothing, unless one of its jobs, or a step of one, had already failed or a job ran out of time, which GitHub
also ends as cancelled.

**Downloads are pinned and verified** before anything runs them:

| What | Where | Check |
|---|---|---|
| protoc 29.3 (release zip, every OS) | `ci/github/install-protoc.sh` through `.github/actions/pinned-sources` (Actions cache, download on a miss); the `ci/linux` Dockerfiles | SHA-256 per asset, kept in the script and the Dockerfiles (protobuf publishes none), checked on every use: a cache hit too |
| Tenderdash v3.0.0-dev.1 sources (`github.com/dashpay/tenderdash/archive/v3.0.0-dev.1.zip`), which tenderdash-proto's build script would download | `ci/github/tenderdash-sources.sh` through `.github/actions/pinned-sources` | SHA-256 pinned in the script, checked on every use; the pin names the rs-tenderdash-abci rev in `rust/Cargo.lock`, and the job fails when the lock moves |
| Ubuntu packages of the `tauri` set (a superset of `rust`) | `ci/github/linux-host-deps.sh` through `.github/actions/linux-host-deps` (Actions cache per runner image) | apt's signed indexes on a download; on a cache hit, `ci/github/apt-cache.sh verify` (below) |
| cargo-cyclonedx 0.5.9 (CycloneDX's Linux x86_64 release tarball) | `ci/github/install-cargo-cyclonedx.sh`, `release.yml` sbom (Actions cache, download on a miss) | SHA-256 pinned in the script (equal to the digest GitHub lists for the asset), checked on every use: a cache hit too |
| Dash Core v24.0.0 | `regtest/scripts/fetch-dashcore.sh` | SHA-256 per platform, also on every cache restore |
| Android platform, build tools and NDK | `ci/github/android-sdk.sh`: `android-check` and `release.yml` | SHA-256 per zip, kept in the script |
| Gradle, its wrapper and every Gradle dependency | `ci/github/android-gradle-setup.sh`: `android-check` and `release.yml` | SHA-256: the script's for Gradle and the wrapper, `ci/android/verification-metadata.xml` for the dependencies, whichever repository serves them (Google's Maven Central mirror first) |
| dash_hash 1.4.0 | `nightly.yml`; `regtest/Dockerfile` | SHA-256 of the commit archive; of the tag archive in the image |
| cargo-nextest 0.9.152 | `ci.yml` | pinned `taiki-e/install-action` verifies the release checksum and has `fallback: none` |
| uv 0.12.23 | `nightly.yml` | version pinned through `astral-sh/setup-uv` |

## `ci.yml`

| Job | Runner | Steps |
|---|---|---|
| Rust lint | the build pool or `ubuntu-24.04` | `ci/github/windows-paths.py` and `windows-paths-test.py`; `funds-gate-test.py`; `ci/release/stored-formats.sh check` ([`STABLE-SIGNING.md`](release/STABLE-SIGNING.md)); `main-suite-test.sh`, `main-result-test.sh`, `nightly-result-test.sh`, `pr-jobs-test.sh`, `playwright-files-test.sh`, `side-by-side-test.sh`, `npm-audit-test.sh`, `build-pool-test.sh` and `fuzz-test.sh`; `tools/drive-disconnect-fee-probe/check-pin.py`; `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`, then again with dw-app's `selftest` and dwcli's `mix-shield-test` and `platform-addr-fund` features; `apps/desktop/scripts/licenses.mjs --check-cargo` and `ci/github/third-party-licenses-test.py` ([third-party licenses](third-party-licenses.md)); `cargo install cargo-deny --version 0.20.2 --locked`, then `cargo deny --locked check advisories bans` (BL-151, `rust/deny.toml`) |
| Rust tests (Linux) | `ubuntu-24.04`; the library shards also on the build pool | `ci/github/rust-tests.sh`, in three kinds of job. **Library build** compiles every package's library tests once, and dw-app's again with its `selftest` feature, and uploads them as nextest archives (two build jobs to avoid the OOM in #1312; `ci/github/rustc-one-large.sh` compiles dw-engine and dw-app one at a time); on `main` it saves the `ci-Linux` cache. **Library shards** run the archives without a compiler or the Rust cache: three, or one when a pull request tests neither the whole workspace nor dw-engine; shard 1 also regenerates the Tauri bindings and compares them. **Binaries, integration, docs and features** has a build of its own, with four build jobs, because its 108 test programs are too large to hand over. Both builds leave out debug information (`CARGO_PROFILE_DEV_DEBUG=0`). It runs `--bins --test '*'`, Cargo's doc tests, then the dwcli, dw-engine and dw-app tests that need a debug feature. A pull request that changes the pinned Platform revision or the fee bounds (`credit_costs.rs`, `credit_transfer.rs`, `withdrawal.rs`, `shielded_pool.rs`, `fee_bound_tests.rs`, `keys_policy.rs`, `registration_platform.rs`, `platform_fund*`, a line about `Limits`' bounds in `platform_moves.rs`, the masternode withdrawal's `drive.rs` or its tests, or the `fee-meter` feature, in dw-engine) also runs `ci/github/fee-bounds.sh` (#2687): what Platform charges, metered by Drive's own storage, against the fees the app shows. A run started by hand always does. The required `Rust tests (Linux)` check aggregates the jobs' results on a light runner, and on a pull request those of the lint and the renderer job. |
| Tauri renderer | the build pool or `ubuntu-24.04`, Node 24, pnpm | `apps/desktop`: `pnpm install --frozen-lockfile`, `pnpm tokens:check`, `pnpm typecheck`, `pnpm lint` (oxlint: mistakes, no style; see [`lint-known.txt`](../apps/desktop/scripts/lint-known.txt)), `pnpm test` (vitest), `pnpm e2e:load-order`, `pnpm build` and `pnpm build:fixture` at once (`ci/github/side-by-side.sh`; the bundles checked by `scripts/check-bundle.mjs`), `scripts/guard-negative-control.sh` (its nine builds four at a time; on a dispatch, or on PRs touching the guard/Vite config/`src/fixture/`; nightly for `main`), `selftest-judge-test.sh`, and `dw-protx` `no_operator_signing` on renderer-only PRs |
| UI tests (Playwright, axe) | `ubuntu-24.04` in `mcr.microsoft.com/playwright:v1.65.2-noble` | no Rust and no engine: `pnpm build:fixture`, then `playwright test --project=chromium` on the fixture backend in four shards; a light runner merges the HTML report, without the image (both in `playwright.yml`, which `ci.yml` calls on `main` and `ui.yml` on pull requests). WebKit and visual baselines run in `nightly.yml` |
| Tauri E2E (tauri-driver, Linux) | `ubuntu-24.04` | `linux-host-deps.sh tauri` (WebKitGTK, `webkit2gtk-driver`, Xvfb), `cargo install tauri-driver --version 2.1.0 --locked`, then `xvfb-run -a pnpm e2e:tauri`: the debug app with the production renderer and the real engine, driven through one smoke flow; screenshots and logs uploaded as `e2e-tauri-linux` |
| Android compile (phone app) | the build pool or `ubuntu-24.04` | `ci/github/android-compile-check.sh`: clippy for `aarch64-linux-android`, then Gradle compiles the Kotlin and runs the device plugin's unit tests |
| iOS compile (phone app) | `macos-26-intel` | pull requests that change iOS code, and dispatches: `ci/github/ios-compile-check.sh`: `cargo check -p dw-app` for a device and the simulator, which compiles the Swift packages too |
| Phone UI tests | `ubuntu-24.04` in the Playwright image | `main`, dispatches and pull requests that change how the suite runs: `phone-ui.yml` with the project `android-chromium`, less two long files, in four shards |

The Linux Rust jobs install the WebKitGTK development packages first (the `rust` set of
`ci/github/linux-host-deps.sh`, the list in G-01's `apps/desktop/README.md`, through the cached `tauri` set below): once the Tauri crate `rust/crates/dw-app` lands,
`cargo build --workspace` needs them. `ci/linux/Dockerfile`, the Rust builder image, has them too.

The script downloads the packages under a deadline, up to three times, and installs them only once they
are all on disk. The runner image lists its regional Ubuntu mirror first, then `archive.ubuntu.com` and
`security.ubuntu.com`, and reads `noble-security` from `security.ubuntu.com`. apt leaves a stalled mirror
too slowly to finish under the deadline, and all three can be down together (2026-11-19). So when a
download attempt fails (except under Release's live-first, below, which leaves the mirrors alone), the
script puts `azure.archive.ubuntu.com` first, drops the mirrors listed ahead of `archive.ubuntu.com`, and
points the `noble-security` source at the same mirror list, so it keeps `archive.ubuntu.com` and
`security.ubuntu.com` as fallbacks. When the mirror that failed is the Azure one (some runners have it as
their regional mirror, and on 2026-11-20 it was too slow for three attempts), it goes last instead, so
`archive.ubuntu.com` serves the next attempt; apt keeps what the failed attempt downloaded. For a runner
whose first mirror is not Azure's, the attempts therefore go to the regional mirror first, then to Azure,
then to `archive.ubuntu.com`. apt checks every package against Ubuntu's signed indexes whichever mirror
serves it. The download deadline is 6 minutes (`DW_APT_DOWNLOAD_DEADLINE`); the two Rust jobs set 1
minute, since a download takes seconds and a stalled regional mirror otherwise held them for the whole 6
minutes before the Azure mirror served the packages in about a second.
`ci/github/linux-host-deps-test.sh` covers this with stand-ins for apt and runs in the "Release scripts"
job.

**No live download where a cache can serve.** On 2026-11-23 a refused connection to the Tenderdash
archive failed Release's Linux bundle, and an apt outage failed Rust lint. Those two no longer depend on
the network once the cache holds them:

- `.github/actions/pinned-sources`, in every job that ran `install-protoc.sh`, after rust-cache, restores
  protoc and the Tenderdash sources from the Actions cache (key: OS, architecture, protoc version and a
  hash of both scripts), downloads them on a miss with retries, checks each against its pinned SHA-256
  on every use, and saves on a miss, except on a pull request: pull requests read main's entries and
  never write their own, so a new runner image or an edited script cannot make every open pull request
  save a copy and crowd rust-cache out of the repository's 10 GB. A mismatch stops the job before anything is built, with the cache
  key to delete when the cached copy is the bad one. tenderdash-proto's build script reads
  `$CARGO_TARGET_DIR/tenderdash-<commitish>.zip` when it exists instead of downloading, so the action puts
  the archive in `rust/target` and exports `CARGO_TARGET_DIR` as that same directory: every job that runs
  the action already builds there (the release bundles and `ci/github/release-stage.sh` read
  `rust/target`, as do the e2e scripts; the fuzz job's own `--target-dir`
  wins for its output, and its build script still finds the archive). It runs after rust-cache because
  rust-cache hashes `CARGO*` variables into its key.
- `.github/actions/linux-host-deps` runs `linux-host-deps.sh tauri` with its `.deb` files in the Actions
  cache, keyed on the runner image (`ImageOS`, `ImageVersion`), the architecture and a hash of the two
  scripts. Every Linux job that needs WebKitGTK uses it: the tauri set includes the rust set, so Rust lint
  and Rust tests install the few GUI packages more (seconds) and share one entry of about 96 MB per image
  version with the Tauri jobs and Release's Linux job (measured 2026-11-23: rust set 92 MB, tauri set
  96 MB, compressed). A miss downloads as above and saves the `.deb` files with the Ubuntu
  `InRelease` files and `Packages` indexes that list them. A hit installs the cached `.deb` files directly, with no apt source
  configured, once
  `ci/github/apt-cache.sh verify` has checked the chain from the image: each `InRelease` against the
  image's `/usr/share/keyrings/ubuntu-archive-keyring.gpg` with gpgv (only its signed text is read), each
  `Packages` index against the SHA-256 its `InRelease` gives it, and each `.deb` against a `Packages`
  index; release files must also name this image's Ubuntu release and one of the pockets its
  `ubuntu.sources` lists (release, updates, security, backports; never `proposed`). Any break fails the
  job, with the cache key to delete. Pull requests read the entry and never save one, as above.
  Release's Linux job sets `live-first`: with an entry restored, it tries one live download first (60 s
  for the update, 180 s for the download) so that a WebKitGTK security update published since the entry
  was saved reaches the AppImage, and installs the verified cached set only when that download fails. That fallback writes `apt: cache fallback used` to the run summary, so a release built from the cache can be found by searching for that line. The `flatpak` set is not cached, to spare the repository's
  cache budget for rust-cache.
- Still downloaded live: Rust toolchains (rustup), the Flatpak job's packages and Flathub runtime, Flathub's
  shared modules at a pinned commit and the sources they pin (the tray's AppIndicator libraries),
  nightly's `dash_hash` and Docker base images, plus cargo's registry and git sources when
  rust-cache has none. On a miss, each cache above downloads as before.
- Release jobs fetch and verify the Tauri bundler tools before packaging. The AppImage job installs AppRun
  and linuxdeploy into its private Tauri tools directory, and optionally pins the mutable `continuous`
  AppImage plugin (falling back to linuxdeploy's built-in plugin on download failure or mismatch). The
  Windows job checks both NSIS archives before extraction and verifies the files Tauri checks at bundle
  time. Their SHA-256 pins are in `ci/github/tauri-appimage-tools.sh` and `ci/github/tauri-nsis-tools.sh`.
  The AppImage type-2 runtime is pinned to a tagged `AppImage/type2-runtime` release in
  `ci/github/appimage-runtime.pin` (version, URL, SHA-256). `tauri-appimage-tools.sh` fetches and verifies it,
  with no fallback, and exports `LDAI_RUNTIME_FILE`, which either AppImage plugin passes to appimagetool as
  `--runtime-file`; without it they download the mutable `continuous` runtime unchecked. The build step
  refuses to start without the verified file, and `ci/github/appimage-runtime.py appimage` fails the job
  unless the built AppImage starts with that runtime. `ci/github/appimage-runtime-test.py` (script-tests)
  checks the pin, the wiring, and that nothing else builds an AppImage or fetches a runtime.
  Residual for #386: release workflows still fetch these tools live under the release no-cache policy,
  so a fresh runner has no verified outage fallback if upstream is unreachable.
- Residual: if the checked Tenderdash archive fails to unzip, tenderdash-proto's build script deletes it
  and downloads it again (its second attempt) without our SHA-256 check. A checked archive that fails to
  unzip means a broken disk or runner, not a bad source.

**Screenshots.** `release.yml` takes its launch screenshots with these helpers:

- `ci/github/macos-launch-screenshot.sh`: `screencapture -l` of the process's largest on-screen window, found
  with `ci/github/macos-window-id.swift`, plus the whole screen;
- `ci/github/windows-launch-screenshot.ps1`: the primary screen through `System.Drawing`.

The macOS helper fails the step when the app exits early or shows no window; the Windows one when
it exits early. They run only on CI runners and in containers, never on a developer's Mac (`CLAUDE.md`).

**Caching.** `Swatinem/rust-cache` caches `~/.cargo` and the dependency part of `rust/target` per job,
keyed on `Cargo.lock` and the toolchain. rust-cache hashes `rustc -vV` of every installed toolchain into the
key, so every Linux job that restores the `ci-Linux` or `ci-lint-Linux` cache (Rust lint, Rust tests, Tauri E2E, the Linux
deep-links leg and `release.yml`'s Linux build) uninstalls every toolchain but
`rust/rust-toolchain.toml`'s (`ci/github/rust-toolchain-only.sh`): with the image's stable left in, a runner image that bumps it moves
every job to a key that nothing has saved yet. A cold run builds the whole platform graph: it takes about 25–90 minutes per job,
depending on the job and the runner (about 45 for `Rust tests (Linux)`, which takes under 20 warm), and a warm one much less.
`ci.yml`'s `rust-linux-build` saves `ci-Linux` on full `main` runs (caching only the default-feature
dependencies, without the debug features of `rust-linux-integration`), its `lint` saves `ci-lint-Linux` (about 0.5 GB: clippy's
results for the dependencies, which `ci-Linux` does not hold) on every `main` run whose key is new, and `nightly.yml`'s `macos` and `windows` jobs
save `ci-macOS` and `ci-Windows` on `main`; all other CI and nightly jobs restore them and never save (nightly's fuzz job
keeps its own cache, since it also installs a nightly toolchain; `release.yml` uses no Actions cache). Each restoring job installs its toolchains
as the saving job does, since the key hashes every installed toolchain: only `rust/rust-toolchain.toml`'s on
Linux, and that plus the image's stable on macOS and Windows. A cache is saved only when its job
succeeds, except `ci-Windows`, which is saved after a failed or timed-out clippy or test step too. Past the repository's cache limit (10 GB by default), GitHub evicts the least recently
used caches, so a branch whose workflows still save their own caches can push `main`'s out. On 12-01 the main caches
were `ci-Linux` 5.0 GB, `ci-macOS` 1.8 GB, `ci-Windows` 3.1 GB when last saved, and about 0.4 GB of node, apt and
pinned-source caches: with `ci-mingw-Linux` (1.6 GB) as well they did not fit, and `ci-Windows` was evicted.
Without it they came to about 10.3 GB. On 12-29 they came to 11.6 GB, no `ci-Windows` was among them, and the
nightly's Windows jobs (the deep-link job restores `ci-Windows` too) compiled everything.

**Disk.** The hosted runners have less free disk than agentbox, so the workflows set
`DWD_MIN_FREE_GB=5` for `scripts/disk-guard.sh`. The nightly and release jobs and `ci.yml`'s Tauri E2E
and deep-link jobs delete the preinstalled .NET, Android, GHC and CodeQL trees first
(`ci/github/linux-free-disk.sh`). `Rust tests (Linux)` does not: its runner starts with about 90 GB free and
ends a cold run with 71 GB free and a 16 GB `rust/target`; its last step reports the disk use.

## Funds review gate (`funds-gate.yml`)

A pull request that changes a funds path merges only with two records for its **exact head commit**: a
funds-reviewer verdict and an Opus code review, both approving. The funds paths are listed in one file,
`ci/funds-paths.txt`. All of dw-engine counts, except the files its `!` lines name as not funds (for example rates,
CSV export, avatars, banners and governance voting; the file has the full list), so a
new engine file is gated from the start. So do the keys, vault, PSBT, ProTx, CoinJoin and units crates, the
CLI wallet, the wallet files, app.sqlite's hold and barrier records, the bridges that carry these to the UI
(Tauri commands and capabilities), the renderer's amount and send logic and the
screen view-models that build money requests, the dependency pins, and the gate itself. Check a branch with
`git diff --no-renames --name-only -z origin/main... | ci/github/funds-gate.py match -z`.

A record is an HTML comment in a top-level pull request comment (the Conversation tab; a review body or an
inline review comment does not count) by the repository's owner, a member or a collaborator (bots never
count). An approve must sit on a line of its own, starting at the first column, outside a `>` quote or a code
block, so quoting a verdict never casts one. A block counts wherever its marker appears, mid-line, quoted or
in code included, because a stray block can only refuse; within one comment a block wins. To lift a block,
post a new approve after every comment that quotes it. Post records with `funds-gate.py record`: it puts the
record on the comment's first line and refuses a note that contains one. A hand-written approve in or after a
list may not be read.

    <!-- dwd-review kind=funds verdict=approve sha=<40-hex head> model=claude-opus-5-5 -->
    <!-- dwd-review kind=review verdict=approve sha=<40-hex head> model=claude-opus-5-5 -->

Reviewer lanes post one with `ci/github/funds-gate.py record --repo dashpay/dashpay-desktop --pr <N>
--sha <head they reviewed> --kind funds|review --verdict approve|block --model <their model> [--note-file F]`.
It refuses when the head has moved since the review, and refuses any model but Opus (`claude-opus-…`); Sonnet
is never a reviewer. Rules:

- Only records naming the current head count. Any push, a merge of main included, makes the old ones stale.
- For each kind, the latest record at the head wins: `verdict=block` withdraws an earlier approve. "Latest" is
  by the comment's creation time; editing an old comment changes its record in place.
- A pull request that changes no funds path passes with no records.
- If the API truncates the file list, the gate treats the pull request as funds.

`funds-gate.yml` runs on `pull_request_target` (opened, pushed, reopened, ready for review, edited: a base
change alters the file list), on a pull request comment that adds, edits or deletes a record, and on a
dispatch (`gh workflow run funds-gate.yml -f pr=<N>`). For a pull request into `main` it posts the commit
status **Funds review gate** on the head: pending while it checks, then success or failure; an error after it
reads the pull request leaves it pending. If that first read fails, the previous status stays until the next
run, but the drain's check refuses on any error. A pull request into another branch gets no status, because a
status belongs to the commit and a stacked pull request at the same commit must not turn it green. If the head
or base moves while it reads the file list, it reads again, up to three times. It runs the gate from the pull
request's base branch (comment runs: the default branch), never from the pull request, and checks out no pull
request code. `main` requires the status (ruleset `main-reviewed`; not the job, whose run passes on a refusal), and
only one that a GitHub Actions run posted counts, not a person's token. A workflow on a branch could still post it,
which is one reason the drain checks again. If it is missing, stuck pending or out of date, dispatch the workflow from
`main`. `main` also requires the status `drain-batch`, which by convention only the PO's drain script posts, so a ready pull
request shows as blocked until the drain merges it. The PO's drain script runs the same `funds-gate.py check
--sha <head>` from origin/main before every merge and refuses on anything but a pass. That fresh check is the
authoritative one: a change to `ci/funds-paths.txt` on main does not re-run the status on open pull requests,
but the drain reads the new list. `lint` runs `ci/github/funds-gate-test.py`, which also checks that every
pattern in `ci/funds-paths.txt` still matches a tracked file.

## UI tests (U-07)

The renderer is tested in a browser against the **fixture backend** (`apps/desktop/src/fixture/`): Tauri's
mock IPC answers the generated commands (`src/api/generated/commands.ts`, typed by `CommandArgs` and
`CommandResults`) from a scenario's data and emits `engine://event` like dw-app's bridge. Nothing of the
engine is built or linked. Scenarios: `funded` (default), `empty`, `no-wallet`, `locked`, `large`, `xss`,
`dashpay-no-identity`, `dashpay-registering`, `dashpay-registered`, `lock-report-omitted`,
`lock-report-omitted-settles`, `lock-report-pending`, `lock-report-resolved`, `lock-report-call`, and `error-<class>` for each `ErrorData` class (see
`apps/desktop/README.md` for the URL parameters).

**No fixture marker or fixture literal in production.** The renderer imports the fixture only under the build-time constant
`__DW_FIXTURES__`, which is true for `vite` (dev server) and `vite build --mode fixture` and false for
`vite build`, so the production bundle has no fixture chunk. Vite's `noFixtureModules` plugin fails a
production build whose chunks hold any `src/fixture/` module, any module whose source carries the line
`// dw-fixture-module` (every fixture module starts with it, `fixture.test.ts` checks, so a copy or a
rename outside `src/fixture/` still fails), or the mock IPC, whatever imports it, and
`scripts/check-bundle.mjs` runs at the end of both builds. `dist/` fails if it contains the fixture's
sentinel string, Tauri's mock IPC or any **fixture sentinel**, derived on each build by
`scripts/fixture-sentinels.mjs` from the fixture modules, every file in `src/fixture/` of a type Vite loads
as a module (`.ts .tsx .mts .cts .js .jsx .mjs .cjs`), the `*.test.ts` vitest runs excluded, and from its
test data, the engine's vectors in `src/fixture/vectors/` (listed in `TEST_DATA`, of a type the script reads:
JSON). No module imports the vectors, but a copy loaded as `?raw`, `?url`, `?inline` or a JSON module would
ship them; a file in `src/fixture/` of any other type fails. A sentinel is a string literal (in test data, a
string value or key) of at least 8 printable characters that is not a plain word (one that is, once
surrounding spaces and punctuation are trimmed, needs 20) or an integer of 7 digits or more (the PRNG seed
`20261006`), less the literals the generated bindings (`src/api/generated/`, which
`codegen::tests::bindings_are_current` keeps exactly what dw-app writes) also hold in values, literal
types or field names, the error codes, transaction types and keys, computed rather than listed, less the
engine's sentences the app itself knows (`ENGINE_WORDS`), and less `GENERIC`, literals a
production dependency holds too. `GENERIC` is empty: an entry needs a reason, a generic shape (a power of
two, a published PRNG constant, an alphabet; `sentinels.test.ts`) and a real collision, since `--production`
fails when `dist/` does not hold it. Every fixture module and test-data file must contribute a sentinel (or
be listed in `NO_SENTINEL` with a reason), and `fixture.test.ts` pins the exact list of files in
`src/fixture/`, so moving one out or adding one of another type fails there. Every file in the output is
scanned, chunks and emitted assets of any type, and so is every base64 `data:` URL in one, decoded; each
is also read with its `%XX` escapes decoded (an SVG is inlined percent-encoded) and its digit separators
dropped (a `?raw` copy of a module keeps `9_999_999`). `dist-fixture/`
fails unless it holds both markers and every sentinel of the modules (the positive control); the fixture
build does not bundle the test data, so its sentinels are expected only to be absent from `dist/`. The
negative controls, `scripts/guard-negative-control.sh` (in `ci.yml` and `nightly.yml`), each import an unmarked copy in
`src/guard-copy/` from `main.tsx` and require `pnpm build` to fail at that file's sentinels: a copy of
`wallet.ts`, a new fixture module of type `.mts` and its copy, a copy of `errors.ts`, whose error codes are
exempt but whose messages are not, and a copy of `vectors/accept.json` loaded six ways: `?raw` (a string in
a chunk), `?url` (an asset of its own), `?inline` as `.txt` and `?url&inline` (base64 `data:` URLs),
`?inline` as `.svg` (percent-encoded) and as a JSON module (Vite fails `x.json?inline` itself).
What the check proves is that no fixture marker or sentinel is in `dist/`. It works per literal, not
per function: fixture code whose bundled part holds no sentinel (one function of an unmarked copy
imported by name, the rest tree-shaken away) would not be found, and neither would a copy deliberately
compressed or re-encoded as UTF-16, the same limit (BL-132). `pnpm tauri build` runs `pnpm build`, so
every app binary passes the check. dw-app has no fixture mode (`--fixture` is an unknown option).

| Suite | Where | What |
|---|---|---|
| `e2e/scenarios.spec.ts` | Chromium, WebKit | every scenario boots on the fixture alone; 8 states (empty wallet, no wallet, locked, loading, open failed, wallets error, history error, unresolved lock report) in light and dark, each with a screenshot artifact and 0 serious or critical axe issues |
| `e2e/screens.spec.ts`, `e2e/a11y.spec.ts`, `e2e/style.spec.ts` | Chromium, WebKit | the four gate screens in light and dark: screenshots, axe and keyboard reach, the UX-SPEC §2 style checks |
| `e2e/errors.spec.ts` | Chromium | each `ErrorData` class rendered with its message, axe-clean; the splash's retry |
| `e2e/lockreport.spec.ts` | Chromium, WebKit | a lock report with omitted flows, artifacts or wallets is unresolved: for good when the omitted ones may be pending, else until the listed artifacts settle and no call runs; a `sent` flow with a step still out is unresolved; a call named only by its label stays unresolved; a failed check says so; a newer lock's drain hides the previous report |
| `e2e/security.spec.ts` | Chromium, WebKit | hostile strings render as text |
| `e2e/visual.spec.ts` | Chromium, `DW_VISUAL=1` only | `toHaveScreenshot` baselines (below) |
| `e2e-tauri/smoke.ts` | WebKitGTK via tauri-driver | the real app on the real engine: lock screen, wrong passphrase refused, unlock, Overview and Transactions of a new regtest wallet, lock again |
| `e2e-tauri/onboarding.ts`, `settings.ts`, `tools.ts` | WebKitGTK via tauri-driver | nightly: the real app with SPV against a dashd regtest node: create, restore, lock and Forgot passphrase; Settings (General, Security, Wallets, Backups, Advanced) and Wipe; Coin Selection, PSBT, Sign/Verify and Repair |
| `e2e-tauri/atspi-walk.ts` | WebKitGTK via tauri-driver, read over AT-SPI | local only, not in CI yet: every screen reachable without funds or a network, onboarding included; fails if any interactive node Orca sees has no accessible name ([`qa/screen-reader-linux.md`](qa/screen-reader-linux.md)) |

Run them locally with the CI commands:

```sh
cd apps/desktop
pnpm e2e                          # host browsers (pnpm exec playwright install chromium webkit)
scripts/e2e-docker.sh             # the CI job: same image, same commands, as the calling user
xvfb-run -a pnpm e2e:tauri        # the tauri-driver smoke (or DISPLAY from `agent-gui start N`)
scripts/atspi-walk-docker.sh OUT  # the screen-reader check (AT-SPI names), built and run in Docker
```

**Four Chromium shards in `playwright.yml`, WebKit + visual in `nightly.yml`.** Full Chromium runs assign desktop spec
files, longest first, to the currently lightest shard (`ci/github/playwright-seconds.txt` lists each spec's seconds, and
one that is not there counts by its size), then run four shards (`Playwright / shard 1 of 4` .. `4 of
4`, `timeout-minutes: 60` each) with one worker per CPU. `Playwright / report` merges their blob reports into the one HTML report of the
`ui-playwright` artifact, with all shards' `test-results/`. The required check `UI tests (Playwright, axe)` fails unless
the selected suite passed. On a pull request, targeted changes run the smoke specs (`scenarios`, `screens`, `a11y`) plus
the changed desktop specs, ordinary renderer changes run the smoke specs alone, and shared harness changes run all four
shards. A pull request that changes no UI passes without running them. Main runs that select Playwright and
dispatches call the full four-shard suite, and the four-hourly main schedule keeps post-merge coverage when no merge
follows. WebKit
and visual baselines remain nightly coverage.
In `nightly.yml`, `ui-playwright-webkit` runs the WebKit suite in three shards (`--project=webkit`), plus the
Chromium visual baselines (`DW_VISUAL=1 e2e/visual.spec.ts`, blocking) and `scripts/guard-negative-control.sh`
on shard 1.

**Visual baselines.** `e2e/visual.spec.ts` compares the screens in light and dark against
`e2e/visual.spec.ts-snapshots/` (Chromium), and runs only with `DW_VISUAL=1`. The baselines were made in the
Playwright image with `scripts/e2e-docker.sh --update-snapshots`, and run as a blocking check in `nightly.yml`.
A mismatch leaves the actual and diff PNGs in the `nightly-ui-playwright-shard-1` artifact; regenerate the
baselines in the image whenever a screen changes on purpose. The per-state screenshots of the other suites are
artifacts only.

## The phone app

The phone apps build from the same crate and renderer as the desktop app, so a desktop change can break them. What finds
it, and how soon ("`main`" is the full suite there):

| Check | When | Finds |
|---|---|---|
| `android-check` in `ci.yml` | pull requests that change what the phone app compiles; `main`; dispatches | Rust that does not build with `cfg(mobile)` or for Android, clippy on it, Kotlin, the device plugin's unit tests |
| `ios-check` in `ci.yml` | pull requests that change iOS code (the filter is under "Pull request checks"); dispatches. The one pull request job on a macOS runner | Rust and Swift that do not build for a device or the simulator |
| `phone-ui` in `ci.yml` | `main`; dispatches; pull requests that change how the suite runs | the phone layout in Android's browser engine and size |
| Phone UI tests in `nightly.yml` | daily | the phone layout in all three projects: iPhone in WebKit, both phones in Chromium |
| `android` and `ios` in `release.yml` | daily, every release candidate | the release APK and IPA |

A red `android-check` or `phone-ui` on `main` opens the red-main issue, a red phone suite at night the nightly's, a red
daily APK or IPA "Nightly failure: Release on main".
None is a required check.

**Which merges run them.** Over the 262 merges of 12-14 to 12-21, the filter picks `android-check` for 102 and `ios-check`
for 28. #2642, which broke both phone builds of v1.0.0-rc.59, is among both.

**Why an Intel Mac.** On 2026-12-29 and 30 this job waited 88 to 181 minutes for `macos-26` and then ran for 20 to 26; v1.0.3-rc.1's was
dropped after three hours. On `macos-26-intel`, with the same Xcode, it waited 4 minutes and ran for 48. Two other
jobs waited 29 and 38 minutes for one. It has no Rust cache there: only the Apple silicon jobs of `nightly.yml` save one.

**iOS stays off `main`.** GitHub gives the whole organization five macOS runners, and Release's daily run already takes one
for 62 to 82 minutes to archive the iOS app (12-20 to 12-21), which compiles everything `ios-check` does for a device. On
`main` it would add a macOS job to each of 6 to 41 runs a day to learn the same thing a few hours sooner. On a pull request
it is worth the runner, and the filter keeps that to three or four merges a day.

**No cache of their own.** Both restore the desktop jobs' Rust cache for the crates' sources and the build scripts. An
Android cache (621 MB unpacked) would save two of about eleven minutes and push another out of GitHub's 10 GB.

**The suite.** `apps/desktop/scripts/phone-suite.sh` runs a shard, then what failed in it once more, one test at a time:
many tests count painted frames, which a runner busy with four browsers skips. When all of
them pass alone, a warning says how many there were and the shard stays green. A check that finds a known defect is skipped with its issue's number. Measured in the Playwright image on four CPUs with four workers (12-22): WebKit 180 minutes, each Chromium project
about 100. The nightly's 18 shards take 6 to 50 minutes each, six at a time. `main` leaves out `review-locales` (every
sheet in twelve languages) and `transfer-settle` (every width, pixel by pixel), a fifth of the project's time; the
rest is about 20 minutes for each of its four shards.

**A candidate that loses a phone app.** The candidate still publishes, without the file and with a line in its notes.
`phone-candidate.yml` then opens "Nightly failure: phone builds of a release candidate", naming the jobs that failed, and the
next candidate with both apps closes it ([`release/MOBILE-CANDIDATES.md`](release/MOBILE-CANDIDATES.md)).

## Main CI wall time

Measured over the 24 hours to 11-25 05:40Z (Actions API: 13 finished `ci.yml` main runs, 25 `release.yml`):

- Runners were not the bottleneck. A job waited for a runner 0.1 min at the median, 8.5 min at most
  (macOS included). The wait before a main run starts is the one-run-at-a-time concurrency group:
  16 min at the median, 49 min at most (7d52864dc, behind 6e9a194e9).
- A main CI run took 83–130 min (median ~104). Its last job was macOS in 10 of 12 runs, and Windows in the other 2.
- macOS `cargo test --workspace` took 45–90 min: the workspace compile took 5–55 min, and the
  dw-engine unit tests alone ~25 min. The Swift steps added another 10–30 min after it, one by one in the
  same job.
- The repository's Actions caches held 12.1 GB against GitHub's 10 GB cap, so saves evicted other
  caches. In 24 hours the CI Rust cache missed in 3 of 12 macOS runs, 3 of 13 Windows runs and 1 of 13
  Linux runs. A Windows miss costs 29–39 min of compile instead of 4–9. Release's own macOS cache took
  2.3 GB and saved its compile little (6–33 min on a hit, 11–43 min on a miss). Nightly's five Rust
  caches missed every night and were saved again.

So, trimming only (no new runners):

- `macos-swift` ran the Swift side beside `macos` instead of after it (both since removed with the Swift apps).
- A main CI run always finishes. Until 2026-12-22, merges during it queued one run for the newest commit; now each merge has its own run (see "Main").
- A docs-only merge starts no CI run (the docs that tests read still do; on a very large push
  GitHub matches only part of the changed files). A merge never cancels the 02:47 UTC run or a dispatch: the event
  is part of the concurrency group.
- Release builds on tags, at 02:47 UTC and on a dispatch, not on every merge.
- Release's macOS job and nightly (except fuzz) restore CI's Rust cache (`ci-<os>`) and never save one, which
  leaves CI's four (about 9.2 GB) as the only Rust caches the regular workflows save. Delete the old `v0-rust-release-macOS-*` entry once, after the
  merge (`gh cache delete <key>`), or it stays until it ages out.
- When runners are the wait, build and test on other compute (strix, agentbox, the Studio, boat.dev) and merge
  on that green build plus the required checks; fix a regression on main after.

## `nightly.yml`

| Job | What |
|---|---|
| Regtest suites (T1) | `dwcli` built on the runner; the regtest image built; then, once that setup has passed, each as its own step so one failure does not hide the rest: the harness smoke tests, `l1-sync`, `l1-send`, `l2-tools`, `move-mixed`, `restore`, the dw-engine live-dashd tests (SPV, restored UTXOs, header backfill and payout-change mempool), the functional tests `dwd_mn_chainlock.py` and `dwd_coinjoin_probe.py` (Docker), and on the host against the verified v24 release from `regtest/scripts/fetch-dashcore.sh`: `coinjoin` (`dwd_coinjoin_client.py`), `masternodes` (`dwd_masternodes.py`), `governance` (`dwd_governance.py`), `protx` (`dwd_protx.py`, plain and `DWD_MG04_V24=1`) and `shared` (`dwd_shared.py`); then, once `dwcli` has built, its tests with each debug feature: `--features invitation-create-test`, `--features platform-addr-fund` and `--features mix-shield-test`. JUnit XML and logs are uploaded as `regtest-logs`. |
| Release check (MG-04b sending override) | The release leg of `dw-engine`'s `tests/mg04b_release_check.rs` (MG-04b D71): `cargo test --release -p dw-engine --features test-support --test mg04b_release_check --locked`. Its `const` assert fails the build if the shared-masternode sending override is compiled into a release build; PR CI runs only the debug legs. |
| Release check (dwcli `mix-shield-test`) | The release leg of `dw-engine`'s `tests/mix_shield_release_check.rs`: `cargo test --release -p dw-engine --features test-mix-shield --test mix_shield_release_check --locked`. Its `const` assert fails the build if the regtest suite's test-only CoinJoin calls (`mix_shield_test`) are compiled into a release build; the nightly builds its `dwcli` with `--features mix-shield-test` (debug) for `move-mixed`. |
| Platform fee bounds (#2687) | `ci/github/fee-bounds.sh`: the eleven `dw-engine` tests behind the `fee-meter` feature, built with Drive's own storage. Ten meter what Platform charges and fail when it exceeds the fee the app authorizes; one compares where Drive pays an owner-key withdrawal with the app's copy of that rule (#2729). Each is checked by name, so a renamed or skipped test fails the job. The feature builds RocksDB, so no other build has it. |
| Fuzz the untrusted-input parsers (H-02) | `scripts/fuzz.sh .fuzz 900`: every libFuzzer target of `rust/fuzz` for 15 minutes, four at a time (`DW_FUZZ_JOBS`), Linux only, never on pull requests (see "Fuzzing" below). The corpus carries over from night to night in the Actions cache (`fuzz-corpus-*`); findings and logs are uploaded as `fuzz-findings`. |
| Kill -9 matrix (H-03), shielded prover warm-up (E0-12) | `cargo test -p dw-engine --lib --locked kill9 -- --ignored --skip kill9_finding`: each row runs a wallet operation in a child process (the test binary again), kills it with SIGKILL at a named point, opens the same data folder again and checks what it finds (`rust/crates/dw-engine/src/kill9/mod.rs`). A `kill9_finding_<issue>` row reproduces an open issue and is skipped until its fix; run one by hand with `cargo test -p dw-engine --lib kill9_finding_<issue> -- --ignored`. Then, from the same build of dw-engine: the `shielded_warmup` example (`cargo run -p dw-engine --example shielded_warmup --locked`), a cold process: it builds the Halo 2 proving key (no network). The shielded pool (`platform-wallet/shielded`, `platform-wallet-storage/shielded`: halo2, orchard) is on in every build since 0.1, so PR CI builds, lints and tests it. Cost: [`docs/research/shielded-cost.md`](research/shielded-cost.md). |
| UI tests (Playwright WebKit, visual) | Three shards of `--project=webkit` inside the pinned Playwright image, plus Chromium visual baselines (`DW_VISUAL=1 e2e/visual.spec.ts`, blocking) and `scripts/guard-negative-control.sh` on shard 1. |
| Phone UI tests | `phone-ui.yml` with all three projects of `playwright.mobile.config.ts`, in 18 shards, six at a time. |
| Tauri E2E against dashd (onboarding, settings, tools) | One debug build of the app and dwcli, then `pnpm e2e:tauri:onboarding`, `:settings` and `:tools` (`apps/desktop/e2e-tauri/`): the real app under Xvfb with SPV against a dashd regtest node. Screenshots and logs are uploaded as `tauri-regtest`. The testnet flows (`scripts/e2e-tauri-dashpay-testnet.sh`) stay by hand: they need funded wallets, and most write to testnet. |
| Deep links (linux, macos, windows) | U-01: debug `--features selftest` bundle per OS (deb, app, NSIS) tested with `ci/github/deep-links.sh` (scheme registration, OS-opened links, and cold start with a saved `network.json`). |
| macOS (engine) | `cargo test --workspace --locked -j2` on `macos-latest` (`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`), saving the `ci-macOS` Rust cache on `main`. |
| Windows (engine) | `cargo test --workspace --locked` (`dw-app` included, #3148) and MSVC `cargo clippy --workspace --all-targets`, then `-p dw-app --features selftest`, on `windows-latest` (the only Windows lint), saving the `ci-Windows` Rust cache on `main`. |

GitHub runs `schedule` triggers only from the repository's default branch, which is `main`. To start a run by
hand: `gh workflow run nightly.yml --ref main`. A first job, `decide` (`ci/github/nightly-decide.sh`), skips the eleven
jobs below when this very commit already passed all of them and no newer run of it failed, was cancelled or is unfinished;
if it cannot read the earlier runs, they run. It skips them in a scheduled run too when another nightly on `main`, scheduled or
started by hand, began that UTC day, was not cancelled and, as its jobs show, runs them or ran them: GitHub sometimes starts the schedule
hours late, and a run started by hand in the meantime takes its place. While the other one has not decided, both run. A run started by hand is never skipped for that. A re-run, or a dispatch with `-f force=true`, always runs them. The stable
gate passes over a run that skipped them and judges the one behind it. The nightly's overall status is all eleven jobs' (regtest,
release-check, fee bounds, fuzz, kill -9, WebKit/visual Playwright, phone UI, Tauri E2E against dashd, deep-links, macOS and Windows).

A run on `main`, scheduled or started by hand, ends with the job "Report the nightly's result" (not in the table: it tests nothing). If one of
those eleven jobs failed or ran out of time, it opens the issue "Nightly failure: GitHub Actions", labelled
`nightly-failure`, or adds a comment to the open one; if all eleven passed, or were skipped because the commit
had passed, it closes it (`ci/github/nightly-result.sh`). A night cancelled by hand before anything failed reports nothing. A run on another branch or a tag reports nothing, and neither does a night
that ends after a newer one whose suites are done, or a scheduled run skipped because `main` had its nightly that day. A newer night that was cancelled by
hand before anything failed does not count there. If a night cannot read the newer ones, it
fails and leaves the issue as it is. The job can fail on its own (the checkout, or the issue API), which also
turns the run red: then the eleven jobs' results say whether the night passed.

### Fuzzing (H-02)

`rust/fuzz` (crate `dw-fuzz`, a workspace member) has ten libFuzzer targets for the outside data below, each
calling the entry points the app calls with it:

| Target | Input | Entry points |
|---|---|---|
| `link` | an opened, dropped, pasted or scanned link | `dw_uri::deeplink` (`classify_link`, `normalize_invitation`, `DashPayUserLink::parse`, `DashPayContactCode::parse`, `dpns_label`), `dw_uri::ext::parse_payment_uri` / `parse_payment_string`, `dw_uri::redact`; checks that a link the stash keeps is cut whole from a log line |
| `send_input` | text pasted on the Send screen or typed as an address | `dw_uri::core::handle_uri` (every network), `dw_uri::keyio` (`classify_address`, `decode_destination`, `decode_platform_destination`, `decode_secret`), amounts, `qr_matrix`; checks address and amount round trips |
| `qr_image` | an image scanned for QR codes, up to 2 million pixels: larger ones need more than the time limit in the instrumented build | `dw_desktop::qr::decode` |
| `psbt` | a PSBT file or clipboard text | `dw_psbt::parse`, then `analyze`, `spent_output`, `input_signed`, `finalize`, `extract`, `fee_rate_per_kb`; checks the binary and base64 round trips |
| `dumpwallet` | a `dumpwallet` file | `dw_compat::dump::parse`, `write`, the label escaping, the mnemonic check |
| `listdescriptors` | `listdescriptors true` output, a descriptor | `dw_compat::descriptor::parse_listdescriptors`, `PkhDescriptor::parse` (checks that a written descriptor reads back when its checksum can be computed; a key outside the descriptor charset, such as `pkh(é/0/*)`, still goes to the parser) |
| `walletdat` | an SQLite wallet.dat's records (SQLite itself is fuzzed upstream) | `dw_compat::walletdat::SqliteWallet::from_records` (what `read_sqlite` streams its rows into), `hd_root` without a passphrase and, for an encrypted wallet, with the passphrase the input carries |
| `walletdat_bdb` | a legacy Berkeley DB wallet.dat file, with a passphrase | `dw_compat::walletdat::read_bdb_bytes` (`dw_compat::bdb`'s page, internal-node and overflow reader, then the record parser), `hd_root` as for `walletdat` |
| `avatar` | avatar bytes from a profile's URL with its zoom crop; a picked picture with its crop | dw-engine's avatar decoder (`ingest`, `ingest_file`, through the `fuzzing` feature's `platform::fuzzing`) |
| `invitation` | an invitation link | the claim's parser (DP5-01's normalization, then platform-wallet's `parse_invitation_uri`) |

The wallet targets try the passphrase only when the wallet's `mkey` records ask for 50 000 key derivation rounds or
fewer in total (`FUZZ_ROUNDS`); the import itself allows up to 10 000 000. Above the cutoff a passphrase attempt
takes long enough that libFuzzer would report a slow input, so those inputs stop after the unencrypted checks.

Seeds (`rust/fuzz/src/seeds.rs`) are the existing test vectors (`testdata/`, dw-uri's link corpus), plus inputs
built from fixture keys: avatar pictures with generated pixels; a version 3 special-transaction PSBT; the records
of `desc_plain.dat` encrypted as Core encrypts them, but under a 25-round `mkey` so the passphrase attempt decrypts
them; `bdb_tree_overflow.dat` (the plain HD wallet as an internal root over two leaves, with one value in an
overflow chain); and claimable regtest invitation links the library encodes (with `--features engine`). `rust/fuzz/regressions/psbt/` holds one fuzz
mutation, the input that found the special-payload bug; it is replayed as a rejection, and the accepted version 3
PSBT seed replays the fix.

`cargo test --workspace` replays every seed of the eight targets that build without the `engine` feature, and
every input saved under `rust/fuzz/regressions/<target>/` (a minimised finding kept after its fix), through the
same harness on stable, in about 3 seconds of a debug build on a desktop-class x86-64 workstation (about 2 s of CPU time); `cargo test -p dw-fuzz --features engine` adds `avatar` and `invitation`.

No target covers yet: image-to-route dispatch, the InstantLock decoding of an invitation at claim time, peer
frames and governance messages, Platform profile and contact documents, native backup headers and bodies, vault
files, and `settings.json`. The roadmap's H-02 criterion of 24 hours without a crash has not been met yet: the
targets have run for 60 seconds each, and nightly runs 15 minutes each and allows an input 60 seconds.

Run it locally with cargo-fuzz 0.13.2 and the pinned nightly (`rustup toolchain install nightly-2026-10-09`,
`cargo install cargo-fuzz --version 0.13.2 --locked`):

```sh
scripts/fuzz.sh ~/dw-fuzz 1200         # every target, 20 minutes each
scripts/fuzz.sh ~/dw-fuzz 600 psbt link # some targets
```

The build is release with debug assertions, overflow checks and AddressSanitizer. A target that finds a crash,
an input slower than 30 s (`DW_FUZZ_TIMEOUT`) or more than 4 GB of memory (`DW_FUZZ_RSS_MB`) leaves the input in
`<work dir>/artifacts/<target>/` and fails the script. To fix one, from `rust/`: reproduce it with
`cargo +nightly-2026-10-09 fuzz run --fuzz-dir fuzz --target-dir target/fuzz --features libfuzzer,engine <target> <input>`,
minimise it with `cargo … fuzz tmin … <target> <input>`, fix the parser, and commit the minimised input under
`rust/fuzz/regressions/<target>/` so the replay test fails without the fix.

## `release.yml` (PK-01, PK-02; 0.1)

On a tag `v*`, the 02:47 UTC schedule and a dispatch; a push to `main` no longer starts it (pull requests that change the release scripts, `release.yml`, `packaging/` or the app version run only `script-tests` and `decide`; see Triggers below). One job per OS builds the release-profile app without the
`selftest` feature (each job restores CI's `ci-<os>` Rust cache and saves nothing; Node 24, pnpm; the Windows `unistd` shim as in
`ci.yml`):

| Job | Runner | Output (staged by `ci/github/release-stage.sh` as `dashpay-desktop-<version>-<suffix>`) | Measured (cold cache, rel6) |
|---|---|---|---|
| macOS | `macos-26`; `macos` and a candidate's `macos-sign`: `macos-15-intel` | Two `macos-build` jobs, side by side, each run `pnpm tauri build --target <triple> --no-bundle` for `aarch64-apple-darwin` and `x86_64-apple-darwin` and upload the binary; the `macos` job joins them with `lipo` (failing unless the result holds both arm64 and x86_64) and runs `pnpm tauri bundle --target universal-apple-darwin --bundles dmg` with the same config merges, compiling nothing. It stages `macos-universal.dmg` ad-hoc signed (`signingIdentity "-"` in `tauri.conf.json`), with no notarization and no secrets in this job. That staged file is the published candidate disk image only when `DW_RC_MACOS_SIGNING=0` and `DW_SIGN_RC` is not `1`. Otherwise it is not | 45 min (build 42) |
| Windows | `windows-2025` | `pnpm tauri build --bundles nsis`: `windows-x64-setup.exe`, unsigned | 33 min (build 28) |
| Linux | `ubuntu-22.04` | `pnpm tauri build --bundles appimage,deb`: `linux-x86_64.AppImage`, `linux-amd64.deb`. Built on 22.04, not 24.04, so both need glibc 2.35 at most and start on Ubuntu 22.04 and Debian 12 (#2155); `ci/github/linux-glibc-floor.sh 2.35` fails the job when the `.deb`'s binary or any ELF file in the AppImage needs a newer `GLIBC_` symbol, or when objdump cannot read one. The AppImage bundles the pinned WebKitGTK built on 22.04 by the `webkitgtk` job (`ci/github/webkitgtk.pin`, #2160), not 22.04's own 2.50.4: the job installs it over 22.04's before the build, `webkitgtk-build.sh check-appimage` fails unless every WebKitGTK file in the AppImage has the pinned build's build-id, and `check-symbols` fails if the `.deb`'s binary imports a `webkit_`/`jsc_` function 22.04's own WebKitGTK lacks. The `.deb` and the Flatpak use the system's or the runtime's | 16 min (build 13) |
| WebKitGTK | `ubuntu-22.04` | `ci/github/webkitgtk-build.sh build`: the pinned upstream tarball (version and SHA-256 in `ci/github/webkitgtk.pin`), built with 22.04's gcc-12 and its `apt-get build-dep webkit2gtk` packages, installed into a staging tree that must report the pinned version and need glibc 2.35 at most; uploaded for the linux job. In parallel with the other builds, so the linux job starts when it ends. No Actions cache: `ci/github/release-webkitgtk-cache.sh` reuses the artifact that an earlier `release.yml` run (a `v*` tag, or `main`) built from source on a commit of `main` with the same pin, build script and patch, after checking that run, the SHA-256 (which must be the one the run's own `webkitgtk` job noted as an annotation, because any job can upload an artifact), the tar's paths, the version and the glibc floor; anything else builds from source. A reused build is not offered again, so one is at most 30 days old, the artifact's retention. `gh workflow run release.yml -f rebuild_webkitgtk=true` forces a source build | 2 h 9 min from source (build 2 h 6 min at `-j4`; timeout 240) |
| Linux Flatpak | `ubuntu-24.04` | `flatpak-builder` from the linux job's `.deb` (`packaging/flatpak`, `ci/github/flatpak-bundle.sh`, which gives the metainfo the version as its release): `linux-x86_64.flatpak`; a `cmp` checks its binary is the `.deb`'s, `flatpak info` its version, then `flatpak run` takes the launch check | 12 min (apt 9, build 2) |

The macOS job above does not publish by itself. It skips pull requests (`github.event_name != 'pull_request'`), so a pull-request run of this workflow builds no disk image. `ci/github/release-decide.sh` then picks the candidate path. When `sign_macos` is true (a candidate tag, `DW_RC_MACOS_SIGNING` not `0`, and `DW_SIGN_RC` not `1`), the job uploads the ad-hoc image as `macos-unsigned-dmg` and `macos-sign` signs, notarizes and staples it, then uploads that signed image as `dist-macos`. `checksums` and the GitHub release publish the signed image. When `DW_RC_MACOS_SIGNING=0` and `DW_SIGN_RC` is not `1`, `sign_macos` is false, the job uploads the ad-hoc image as `dist-macos`, and that ad-hoc image is what the release publishes. When `DW_SIGN_RC=1`, `sign_macos` is false even if macOS signing is otherwise on: `macos-sign` does not run, and `.github/workflows/release-publish-signed.yml` later publishes the detached-signed disk image, not the staged ad-hoc file. See [`RC-SIGNING.md`](release/RC-SIGNING.md). On a stable tag (`signed_stable`), `sign_macos` is true unless the repository variable `DW_STABLE_MACOS_LOCAL=1` is set (`DW_RC_MACOS_SIGNING` does not apply): the job uploads the ad-hoc image as `dist-macos`, which `unsigned.SHA256SUMS` lists, and `macos-sign` signs the packed unsigned `.app` archive with `ci/release/sign-macos.sh` and uploads the detached signature, signed disk image and notarized app archive as `macos-signed-v<version>`. The release signer takes those with `ci/release/fetch-ci-macos.sh`, and `release-publish-signed.yml` publishes that signed disk image. See [`SIGNING.md`](release/SIGNING.md).

The `macos` job and a candidate's `macos-sign` run on an Intel Mac: that line is much shorter than the one for `macos-15`, and
opening the app there shows that its Intel half starts (#3146). The Apple silicon half starts in its own `macos-build` job, before it is
packed. The Release run doesn't open a candidate's signed app on Apple silicon; once it is published, `macos-start.yml` opens it on
both kinds of Mac. A stable tag's `macos-sign` stays on `macos-15`, because `release-publish-signed.yml` packs the same archive again there and
compares the bytes. `script-tests-macos` runs on `macos-26`: `publish` waits for it, and Homebrew has no OpenSSL 4 for an Intel Mac.

Before the launch, the Linux, macOS and Windows jobs run the built binary (macOS: out of the staged dmg; Windows:
the installed exe) with `--build-facts` and `ci/github/release-build-facts.sh` fails the job unless it names this
run's version and says Shielded spends are on for mainnet and testnet (`ShieldedStatus.spendsAvailable`, #1951).

Each job then launches the built app for 30 s on an empty `--datadir` with `--network regtest --no-platform
--dapi https://127.0.0.1:1 --window-size 960x640` (nothing syncs, nothing leaves the runner), fails if the
process dies (on Linux also if the page never logs its first frame, `dw-app: startup shell`), and uploads `launch-<os>`. Linux runs the AppImage under Xvfb (`linux-release-launch.sh`); the Flatpak job runs
`flatpak run` with the same script, without `--datadir` (its data dir is under the private HOME);
Windows silently installs the NSIS setup into a private directory and launches the installed exe
(`windows-launch-screenshot.ps1`); macOS mounts the staged dmg and launches the app copied out of it
(`macos-launch-screenshot.sh`). **Only the Linux screenshot shows the app.** On the hosted macOS and Windows
runners the screen capture is black or shows the runner console although the window exists (a real Windows 11
VM renders the same build), so there the check is "the process is alive after 30 s", with the window title
logged; real screenshots of those two come from a person at release time.

Flatpak limits (PK-01):

- The sandbox has no access to the system secret store (no `--talk-name=org.freedesktop.secrets`), so a wallet in
  the Flatpak needs a passphrase. The secret-store option fails closed, and onboarding asks for a passphrase.
- The tray needs an AppIndicator library, which the GNOME runtime lacks: the manifest builds Flathub's
  libayatana-appindicator shared module, and `--talk-name=org.kde.StatusNotifierWatcher` lets it reach the
  desktop's tray. dw-app writes the tray icon under `$XDG_RUNTIME_DIR/app/$FLATPAK_ID`, the one runtime
  directory the desktop outside the sandbox can read.
- `checksums` waits on the Flatpak job, so a Flathub outage or a slow runtime pull holds up every main and tag
  publish. `flatpak-bundle.sh` retries once.
- `packaging/flatpak` is a self-hosted manifest and is not on Flathub. Submitting it needs a `url` + `sha256`
  source (the tagged `.deb`), `<screenshots>` in the metainfo and a `vcs-browser` URL.

The `sbom` job (`ubuntu-24.04`, same conditions as the build jobs) writes two CycloneDX JSON SBOMs with
`ci/github/release-sbom.sh` and uploads them as `dist-sbom`: `sbom-rust.cdx.json`, the `dw-app` crate's
dependencies for every target (`cargo-cyclonedx` 0.5.9), and `sbom-npm.cdx.json`, the renderer's declared
production npm dependencies from `pnpm-lock.yaml` (`pnpm sbom`; build tools such as Vite are not listed). Both carry
the commit's time, no serial number and no machine path. The `checksums` job downloads the five `dist-*` artifacts
(`dist-macos`, `dist-windows`, `dist-linux`, `dist-flatpak`, `dist-sbom`), checks there are seven files (five bundles, two SBOMs),
writes `SHA256SUMS` in `sha256sum` format (file names only), checks it with `sha256sum -c` and uploads everything
as `release-v<version>`.
`ci/github/release-version.sh` names the files: the tag's version for a tag (a plain `vX.Y.Z` must equal
`tauri.conf.json`), else `<version>-dev.<run>.g<short sha>`.

**The daily candidate.** `ci/release/cut-candidate.sh` tags it (what it picks and when it doesn't:
the script's header; tests: `cut-candidate-test.sh`, in `script-tests`). It does not run in Actions: only an account in the
bypass list of the ruleset `release-tags` may create a `v*` tag, a tag pushed with a workflow's `GITHUB_TOKEN` starts no run,
and GitHub starts scheduled runs hours late. The systemd user timer `dashpay-daily-candidate` on the maintainer's build box runs it every hour from
`main` in a clone of its own, and most runs find that the day's candidate exists. By hand, in a full clone:
`ci/release/cut-candidate.sh --dry-run`. The timer's units are in `ci/release/daily-candidate/`; to set it up on another machine:

```sh
gh auth status      # an account in the bypass list of release-tags; git must be able to sign tags, if it is set to
gh auth setup-git
mkdir -p ~/.config/systemd/user
git clone --filter=blob:none https://github.com/dashpay/dashpay-desktop.git ~/.local/share/dashpay-candidates/repo
cp ~/.local/share/dashpay-candidates/repo/ci/release/daily-candidate/* ~/.config/systemd/user/
loginctl enable-linger && systemctl --user daemon-reload && systemctl --user enable --now dashpay-daily-candidate.timer
```

Only one machine may run it. To pause it, label an open issue `release-hold`, or stop the timer. The
label stops stable signing too, so while a stable release is held for a bug, tag the candidate with the fix by hand. A held
day is only in the script's log. Nothing on GitHub says when
that machine is off or signed out; `journalctl --user -u dashpay-daily-candidate` there does. The tag's run makes the 02:47 UTC build defer
(below), so a day has one set of release builds, not two; without a candidate that build still tests the packaging.

**Triggers and publishing (DEC-1058).** The workflow runs on tags `v*` (no longer on pushes to `main`; the
`main`-push publishing path below stays in the script but is historical), on pull requests that touch the release paths,
on its schedule and on `workflow_dispatch`; all but pull requests build and upload CI artifacts with `contents: read`. Only the `publish` job
has write permissions (`contents`, `id-token`, `attestations`; `preempt`'s `actions: write`, below, is used only to cancel runs), and its `if` admits a push to `main` or to a release
tag only when the read-only `decide` job (`ci/github/release-decide.sh`) says `publish=true`: the trigger is a push
to `main` or a tag `vX.Y.Z[-rc.N]`, in `dashpay/dashpay-desktop`, **and the commit is an ancestor of a
freshly fetched `origin/main`**. A fork's pull request, a branch, a dispatch, a dry-run tag and a release tag on a
commit outside `main` therefore never start the job that holds the write token. This check is code of the pushed
commit, like the workflow, so it cannot stop a tag whose own workflow file was edited; that needs an environment
deployment policy or a tag ruleset in the repository settings. `release-publish.sh` repeats the ancestry check
(second line). `decide` also gates the build: a branch push or pull request that changes only `docs/`, `*.md` or
the unrelated workflows skips the build
jobs and so `checksums` (`script-tests` still runs); tags always build, and `main` and dispatches do too unless a tag's run
defers them (below). A new push to a branch
or pull request cancels that ref's running release build. Tags are never cancelled. The concurrency group is per
ref, so a tag's run and a scheduled build of `main` do not exclude each other (on 2026-12-14 v1.0.0-rc.44's macOS
and iOS jobs queued an hour behind the nightly's): a tag's `preempt` job, which like `again` below has
`actions: write` and no other write (enforced by `ci/github/workflow-lint.py`), cancels every unfinished scheduled run and
dispatch on `main`, never a tag or pull request run; and `decide` (with `actions: read`) sets `build=false` on a
scheduled run or a dispatch on `main` that starts while a tag's run (any `v*` tag, dry runs included) is unfinished,
which also skips `script-tests-macos` (`ci/github/release-preempt.sh`, tested by `release-preempt-test.sh`). Both fail
open: if the runs cannot be listed, everything builds as before. `main-result.yml` ignores such a deferred run: a green
Release run whose `SHA256SUMS` job was skipped neither closes the red-main issue nor counts as the last green run. A
push to main no longer starts a release run. When GitHub finds no machine for a job of a tag's run within hours, it drops the
job ("The job was not acquired by Runner of type hosted"; v1.0.2-rc.4's macOS signing on 2026-12-29). The tag's `again` job then
starts `ios-testflight-again.yml` on `main`, which repeats the dropped jobs once the run has ended, up to five attempts in all.
It repeats nothing when a job ran and failed, or when that attempt published. Between the end of the run and its repeat, a
check of the run sees a failure, so the issue about a lost phone app or a failed candidate can open and close again. The
`publish` job checks
out the full history, runs `ci/github/release-publish.sh` and publishes:

- push to `main` (historical: no `main` push starts Release now, so `continuous` stays at the last merge built
  before 11-25 and is no longer repaired automatically): an immutable prerelease `v<version>-dev.<run>+<short sha>` (never edited; skipped if it exists)
  and the rolling prerelease `continuous` with stable names `dashpay-desktop-continuous-<os-arch>.<ext>` and its own
  `SHA256SUMS`. `continuous` is replaced as one generation, with a transaction record (the asset `txn.json`: old and
  new commit, old and new notes, the hash of the new `SHA256SUMS`): recover from an interrupted earlier run (in every
  run, an older one too, which then leaves `continuous` alone), upload the record and every new file as `<name>.new`,
  then per name rename the old asset `<name>.old` and the new one `<name>` (`SHA256SUMS` last), move the tag, rewrite
  the notes, and only then delete the `.old` assets and the record. Any failure after the first rename, and a cancel
  (SIGINT/SIGTERM), rolls back: every name is restored from its `.old` (a name the old generation lacked is
  deleted), the tag and the notes go back (also when the failing API call had in fact taken effect).
  The API is not atomic, so for tens of seconds during the renames a file
  can be missing for the two calls between its renames, or newer than the `SHA256SUMS` next to it (downloaders retry;
  see `verifying.md`). A hard kill or an API outage can leave canonical names missing, `.new`/`.old` leftovers,
  mismatched checksums, or a tag and notes that describe the other generation, until the next publish, whose first
  step repairs all of it: leftover `.new` deleted; a missing name restored from its `.old`; if the binaries do not match
  `SHA256SUMS` the whole old generation is restored, else the `.old` copies are dropped; then the record says which
  generation the assets are, and the tag and notes are set to match it. By hand: rename each `<name>.old` over the
  missing or new `<name>`, delete stray `<name>.new` and `txn.json`, set the tag and notes to the commit of the assets,
  or re-run the publish job. The tag moves after the assets and never backwards (an older run finishing late leaves
  `continuous` alone, after repairing).
- push of a tag `vX.Y.Z[-rc.N]` (on `main`): a full release for `vX.Y.Z` (GitHub marks the highest version
  Latest), a prerelease for `-rc.N`, with the run's files (notes from
  `docs/release/X.Y.Z-notes.md`), nothing rolling. `v0.0.0-rel<N>` dry-run tags only build.
- `actions/attest-build-provenance` runs before the release is written, on every file (the five bundles and both
  `SHA256SUMS`); the stable-named copies have the same bytes, so one attestation covers both.

The publish concurrency group is per ref (`release-publish-main`, and one per tag), never cancelling. GitHub
keeps one pending job per group and cancels the older pending one when another arrives. Historically, main's
builds ran one at a time and a newer pending build replaces an older one, so a burst of pushes skips the immutable release of a
middle commit; `continuous` follows the newest build that published (it never moves backwards, and its notes
name its commit). A tag's
release cannot be displaced by a main push. Repository setting: "Immutable releases" is **on**.
`continuous`, which renamed assets and moved its tag, no longer publishes; it would need the setting off. An interrupted `gh release create` can leave a draft or an incomplete release; the
script then fails with a message rather than treating it as done, and the leftover is deleted by hand. The `decide` job
(read-only) runs `release-publish.sh classify`; `publish` needs its verdict as well as a push to `main` or a `v*`
tag. Dev tags (`v*-dev.*`) do not trigger the workflow. `gh` reads that fail with anything other than a 404 are never read as "absent". The publish script does all the
reads that decide what to write (the immutable release, the `continuous` tag, release and asset list) before its first
write, so a failure there stops it with nothing written; the reads of a recovery or rollback come later, and a failure
there stops that step (the immutable release may already exist by then).

The `script-tests` job runs `ci/github/release-publish-test.sh` (a fake `gh` and a
scratch git repository: which triggers publish and which refuse, the decide verdicts including an off-main tag, and
the `continuous` swap under a failed write, an outage and a kill at every write) on every run. For a dry run against
the real repository: `DRY_RUN=1 ci/github/release-publish.sh publish` after `prepare` runs the reads and prints
each write. Nothing is signed by hand and no PGP key is involved before 1.0; see `docs/release/verifying.md`.

## Retired workflows

- `tauri-selftest.yml` (G-02) was retired in favour of `e2e-tauri-linux` (in `ci.yml`), `macos-qa.yml`, and
  `rc-smoke.yml`. `ci/github/selftest-judge.jq` and `ci/github/selftest-judge-test.sh` remain for the
  `dw-app --features selftest` report contract (`apps/desktop/src/app/selftest.test.ts`).

## Known gaps

1. **Closed: the Swift apps' Windows build.** This gap tracked the SwiftCrossUI app's WinUIBackend launch
   crash and the non-blocking "Windows Swift" job. Both are retired with the Swift apps; the Tauri app is
   the Windows app.
2. **Closed: the schedules fire.** The repository's default branch is now `main`, and GitHub runs `schedule`
   only from the default branch.
3. **Closed: dash-wallet (SwiftCrossUI) on macOS.** Retired with the Swift apps.
4. **Closed: the macOS Swift app's launch window.** Retired with the Swift apps.
5. **rs-x11-hash on MSVC.** dashcore's X11 hash (`rs-x11-hash 0.1.8`) includes `<unistd.h>`, which MSVC
   lacks, though it uses nothing from it. The Windows jobs put an empty one on the include path
   (`ci/windows/unistd-shim`, through `CFLAGS_x86_64_pc_windows_msvc`). A real Windows release needs the same
   shim, an upstream fix, or the `x86_64-pc-windows-gnu` target that dash-evo-tool ships with.

   The shim is on the include path of every C file the Windows jobs compile, not only rs-x11-hash's.
6. **Closed: `dw-app`'s tests were left out on Windows (#3148).** Tauri's Windows binaries need the Common Controls v6
   manifest, and `tauri_build` embeds it into the app's bins only, so test binaries that link Tauri failed to
   load (STATUS_ENTRYPOINT_NOT_FOUND, tauri#13419). With `DW_WINDOWS_TEST_MANIFEST` set, as in
   the Windows job, `rust/crates/dw-app/build.rs` has the linker embed one (`windows/test.manifest`) in every target of
   the crate. No other build sets it, so the app that ships keeps `tauri_build`'s. To run the tests on a Windows machine:
   `DW_WINDOWS_TEST_MANIFEST=1 cargo test -p dw-app`. A test that cannot run on Windows says why
   beside it (`cfg_attr(windows, ignore = "…")`): the saved WalletConnect sessions, the logo cache on disk and the
   AppImage's data folders.
7. **Closed: the nightly SwiftCrossUI AT-SPI demo.** Retired with the Swift apps; the Tauri app's Linux
   screen-reader check is `apps/desktop/scripts/atspi-walk-docker.sh`.
8. **Closed: `tauri-selftest.yml` retired.** Superseded by `e2e-tauri-linux`, `macos-qa.yml`, and `rc-smoke.yml` (`gate.yml` was retired after G-02/G-03).
9. **The U-07 jobs have not run on GitHub yet.** `ui-playwright` and `e2e-tauri-linux` were run locally
   with the same commands (the Playwright image; a private X display on agentbox). Their first
   run on GitHub is the first push of U-07.
