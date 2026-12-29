#!/usr/bin/env bash
# ci.yml, `changes`, on a push to main or on the schedule: prints `full` when this run is to run the full suite,
# else `small` (docs/ci.md, "Main"). Merges set the pace, because GitHub starts this repository's scheduled runs
# 4 to 15 hours late: the first merge at least eight hours after the last full run started runs it. When that run
# failed, the next merge does, so the one that fixes main proves it. The schedule covers a commit that no merge
# follows, and one that already passed the full suite is not run again. A re-run is always full: it may be of a full
# run. Dispatched runs do not count, because main-result.yml does not report them.
#
#   main-suite.sh        reads GITHUB_EVENT_NAME, GITHUB_REPOSITORY, GITHUB_RUN_ATTEMPT, GITHUB_RUN_ID and GITHUB_SHA;
#                        needs gh and jq
#
# A lookup that fails prints `full`.
set -euo pipefail
api=repos/$GITHUB_REPOSITORY/actions

# 0: the run has Rust tests, 1: it skipped them (the small suite, or nothing), 2: its jobs cannot be read.
ran_full() {
  local n
  n=$(gh api "$api/runs/$1/jobs?per_page=100" \
    --jq '[.jobs[] | select((.name | startswith("Rust tests (Linux)")) and .conclusion != "skipped")] | length') || return 2
  [[ $n -gt 0 ]]
}

decide() {
  local since runs id conclusion rc
  if [[ ${GITHUB_RUN_ATTEMPT:-1} -gt 1 ]]; then echo full; return 0; fi
  if [[ $GITHUB_EVENT_NAME == schedule ]]; then
    runs=$(gh api "$api/workflows/ci.yml/runs?head_sha=$GITHUB_SHA&branch=main&status=success&per_page=100" \
      --jq '.workflow_runs[] | select(.event == "push" or .event == "schedule") | .id') || return 1
    for id in $runs; do
      if ran_full "$id"; then echo small; return 0; fi
    done
  fi
  since=$(jq -rn 'now - 8 * 3600 | todate')
  # Newest first: the first full run that finished or is under way decides. A cancelled re-run counts as not passed:
  # the attempt before it may have been red.
  runs=$(gh api --paginate "$api/workflows/ci.yml/runs?branch=main&created=%3E%3D$since&per_page=100" \
    --jq '.workflow_runs[] | select((.event == "push" or .event == "schedule") and (.conclusion != "cancelled" or .run_attempt > 1))
      | "\(.id) \(.conclusion)"') || return 1
  while read -r id conclusion; do
    [[ -n $id && $id != "$GITHUB_RUN_ID" ]] || continue
    rc=0
    ran_full "$id" || rc=$?
    [[ $rc -ne 1 ]] || continue
    [[ $rc -eq 0 ]] || return 1
    if [[ $conclusion == success || $conclusion == null ]]; then echo small; else echo full; fi
    return 0
  done <<< "$runs"
  echo full
}

decide || echo full
