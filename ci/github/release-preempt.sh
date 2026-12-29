#!/usr/bin/env bash
# GitHub Actions (release.yml): a release tag's run never waits behind a scheduled build of main for the
# macOS runners (v1.0.0-rc.44's macOS and iOS jobs queued for an hour behind the nightly's).
#
#   ci/github/release-preempt.sh cancel   job `preempt` (actions: write), on a push of a tag v*
#   ci/github/release-preempt.sh defer    job `decide` (actions: read), on the schedule or a dispatch on main
#
# cancel  cancels every unfinished Release run started by the schedule or by a dispatch on main. It never
#         cancels a tag (push) or pull request run, a dispatch on another ref, or this run.
# defer   appends defer=true to $GITHUB_OUTPUT when a Release run for a tag v* (a push) has not finished, else
#         defer=false; release-decide.sh then builds nothing, so the run ends green with its build jobs skipped.
# Both fail open: when gh cannot list or cancel runs, they warn and the runs build as they would without this.
#
# Needs: gh, jq, GH_TOKEN, GH_REPO, GITHUB_RUN_ID; defer also GITHUB_OUTPUT.
set -euo pipefail

self=${GITHUB_RUN_ID:?}

# unfinished <gh run list filters...>: "<id> <event> <head branch or tag>" for each unfinished Release run but this one
unfinished() {
  local json
  json=$(gh run list --workflow release.yml --limit 100 --json databaseId,status,event,headBranch "$@") || return 1
  jq -r --arg self "$self" \
    '.[] | select(.status != "completed" and (.databaseId | tostring) != $self) | "\(.databaseId) \(.event) \(.headBranch)"' <<<"$json"
}

case ${1:-} in
cancel)
  if ! runs=$(unfinished --event schedule && unfinished --event workflow_dispatch --branch main); then
    echo "::warning::release-preempt: cannot list Release runs; scheduled builds of main keep running"
    exit 0
  fi
  found=0
  while read -r id event head; do
    [[ -n "$id" ]] || continue
    [[ "$event" == schedule || ("$event" == workflow_dispatch && "$head" == main) ]] || continue
    found=1
    if gh run cancel "$id"; then
      echo "release-preempt: cancelled Release run $id ($event on $head)"
    else
      echo "::warning::release-preempt: could not cancel Release run $id ($event on $head)"
    fi
  done <<<"$runs"
  [[ $found == 1 ]] || echo "release-preempt: no scheduled or dispatched build of main to cancel"
  ;;
defer)
  defer=false
  if runs=$(unfinished --event push); then
    tags=$(awk '$2 == "push" && $3 ~ /^v/' <<<"$runs")
    if [[ -n "$tags" ]]; then
      defer=true
      echo "::notice::release-preempt: a release tag's run has not finished; this run builds nothing"
      echo "$tags"
    fi
  else
    echo "::warning::release-preempt: cannot list Release runs; building"
  fi
  echo "defer=$defer" >> "${GITHUB_OUTPUT:?}"
  ;;
*)
  echo "usage: $0 cancel|defer" >&2
  exit 2
  ;;
esac
