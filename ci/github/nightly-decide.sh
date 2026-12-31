#!/usr/bin/env bash
# GitHub Actions (nightly.yml, `decide` job): skip a duplicate Nightly run when this exact commit
# already has a newer-than-all-failures, verified full green Nightly run, and a scheduled one when main
# already had its Nightly today: GitHub can start the schedule hours late, after somebody started one by hand.
#
#   ci/github/nightly-decide.sh
#
# Appends `run=true` or `run=false` to $GITHUB_OUTPUT, and `today=true` when main already had its Nightly
# today: such a run proves nothing, so it reports nothing. Fails open (`run=true`) on any API error,
# forced dispatch (`FORCE=true`), re-run attempt (`GITHUB_RUN_ATTEMPT > 1`), or when any newer
# non-PR run on this commit failed, was cancelled, or is still unfinished — preserving clean-CI
# release gating (`ci/release/stable-gate.sh`).
#
# Needs: gh, jq, GH_TOKEN, GH_REPO, GITHUB_SHA, GITHUB_RUN_ID, GITHUB_EVENT_NAME, GITHUB_OUTPUT.
set -euo pipefail

repo=${GH_REPO:?}
sha=${GITHUB_SHA:?}
self=${GITHUB_RUN_ID:?}
attempt=${GITHUB_RUN_ATTEMPT:-1}
force=${FORCE:-false}
out=${GITHUB_OUTPUT:?}

emit() {
  echo "run=$1" >> "$out"
  exit 0
}

if [[ "$force" == true ]]; then
  echo "nightly-decide: force=true; running all suites"
  emit true
fi

if [[ "$attempt" =~ ^[0-9]+$ ]] && ((attempt > 1)); then
  echo "nightly-decide: run attempt $attempt > 1; running all suites"
  emit true
fi

# nightly_of_today: the id of a run on main, scheduled or started by hand, that was created this UTC day and was not
# cancelled; empty when there is none. It counts once its jobs show that its suites were chosen to run: GitHub lists
# them when `decide` is done. One that skipped them, ended without them or has not decided yet does not count, so this
# one runs: a nightly too many is better than none. Of two scheduled ones, the later gives way.
nightly_of_today() {
  local runs id tested
  runs=$(gh api "repos/$repo/actions/workflows/nightly.yml/runs?branch=main&created=%3E%3D$(date -u +%F)&per_page=100") || return 1
  runs=$(jq -r --arg self "$self" '.workflow_runs[]
    | select((.event == "workflow_dispatch" or (.event == "schedule" and .id < ($self | tonumber))) and .head_branch == "main"
        and .conclusion != "cancelled" and (.id | tostring) != $self)
    | .id' <<<"$runs") || return 1
  while read -r id; do
    [[ -n "$id" ]] || continue
    # `decide` skips all suites or none.
    tested=$(gh api --paginate "repos/$repo/actions/runs/$id/jobs?per_page=100") || return 1
    tested=$(jq -rs 'any(.[].jobs[]; .name == "Regtest suites (T1)" and .conclusion != "skipped")' <<<"$tested") || return 1
    if [[ "$tested" == true ]]; then echo "$id"; return 0; fi
  done <<<"$runs"
}

if [[ "${GITHUB_EVENT_NAME:-}" == schedule ]]; then
  if ! today=$(nightly_of_today); then
    echo "::warning::nightly-decide: cannot tell whether main already had its Nightly today" >&2
  elif [[ -n "$today" ]]; then
    echo "::notice::nightly-decide: run $today is today's Nightly on main; skipping this scheduled one"
    echo "today=true" >> "$out"
    emit false
  fi
fi

if ! runs_json=$(gh api "repos/$repo/actions/workflows/nightly.yml/runs?head_sha=$sha&per_page=100"); then
  echo "::warning::nightly-decide: cannot list nightly.yml runs for $sha; running all suites" >&2
  emit true
fi

if ! runs=$(jq -r --arg self "$self" '
  [.workflow_runs[]
   | select(.event != "pull_request" and (.id | tostring) != $self)]
  | sort_by(.created_at) | reverse
  | .[] | "\(.status)\t\(.conclusion // "null")\t\(.id)\t\(.html_url // "")"
' <<<"$runs_json"); then
  echo "::warning::nightly-decide: cannot parse the nightly.yml runs for $sha; running all suites" >&2
  emit true
fi

if [[ -z "$runs" ]]; then
  echo "nightly-decide: no prior non-PR nightly.yml run for ${sha:0:12}; running all suites"
  emit true
fi

required_jobs='[
  "Regtest suites (T1)",
  "Release check (MG-04b, mix-shield, invite_create_gate)",
  "Platform fee bounds",
  "Fuzz the untrusted-input parsers (H-02)",
  "Kill -9 matrix (H-03), shielded prover warm-up (E0-12)",
  "UI tests (Playwright WebKit, visual), shard 1 of 3",
  "UI tests (Playwright WebKit, visual), shard 2 of 3",
  "UI tests (Playwright WebKit, visual), shard 3 of 3",
  "Tauri E2E against dashd (onboarding, settings, tools)",
  "Deep links (linux)",
  "Deep links (macos)",
  "Deep links (windows)",
  "macOS (engine)",
  "Windows (engine)"
]'

while IFS=$'\t' read -r status conclusion run_id html_url; do
  [[ -n "$run_id" ]] || continue
  # Stop at the first non-green run: if a newer run failed, was cancelled, or is still running,
  # this commit must NOT be treated as already green.
  if [[ "$status" != completed || "$conclusion" != success ]]; then
    echo "nightly-decide: newest prior run $run_id is $status/$conclusion; running all suites"
    emit true
  fi

  if ! jobs_json=$(gh api --paginate "repos/$repo/actions/runs/$run_id/jobs?per_page=100"); then
    echo "::warning::nightly-decide: cannot list jobs of run $run_id; running all suites" >&2
    emit true
  fi

  full_green=$(jq -rs --argjson req "$required_jobs" '
    [.[].jobs[]] as $jobs
    | ($req - [$jobs[] | select(.status == "completed" and .conclusion == "success") | .name] | length) == 0
      and ([$jobs[] | select((.name | startswith("Phone UI tests / ")) and .status == "completed" and .conclusion == "success")] | length) > 0
      and ([$jobs[] | select((.name | startswith("Phone UI tests / ")) and (.status != "completed" or .conclusion != "success"))] | length) == 0
      and ([$jobs[] | select(.status != "completed" or (.conclusion != "success" and .conclusion != "skipped"))] | length) == 0
  ' <<<"$jobs_json") || full_green=false

  if [[ "$full_green" == true ]]; then
    echo "::notice::nightly-decide: commit ${sha:0:12} already passed full Nightly in run $run_id (${html_url:-no-url}); skipping duplicate run"
    emit false
  fi
done <<<"$runs"

echo "nightly-decide: no verified full green nightly.yml run found for ${sha:0:12}; running all suites"
emit true
