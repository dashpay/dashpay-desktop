#!/usr/bin/env bash
# nightly.yml's last job: opens, updates or closes the issue of a red night ("Nightly failure: GitHub Actions").
#
#   nightly-result.sh    reads GH_REPO, RESULTS (the results of the night's jobs), RUN, ATTEMPT, RUN_URL and GITHUB_SHA;
#                        needs gh
#
# Red is a job that failed, had a failed step when it was stopped, or ran out of time, which also ends as "cancelled". A
# job somebody cancelled is no failure: GitHub notes who did on each job it stopped, but not on every one that still
# waited for its turn, so a job that never started goes with the others. A night with no other red job reports nothing:
# it proved nothing either, so it closes no issue. If the jobs or their notes cannot be read, a cancelled job counts as
# red.
#
# An older night, rerun or slower than a newer one, must not open, update or close the issue after the newer one did. A newer
# run counts when its suites ran and are done. One that still runs reports after this one, and one that skipped its suites
# or that somebody cancelled before anything failed has no result.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
source="GitHub Actions"
what="The nightly run of $(date -u +%F) at ${GITHUB_SHA:0:8}"

by_hand() { # by_hand JOB: somebody cancelled it
  [[ $(gh api "repos/$GH_REPO/check-runs/$1/annotations?per_page=100" \
    --jq 'any(.[]; .message | startswith("The run was canceled by @"))') == true ]]
}

red_jobs() { # red_jobs JOBS-PATH: the red jobs go to `red`, and `cancelled` is set when somebody cancelled one
  local jobs id conclusion line waiting=''
  red='' cancelled=''
  jobs=$(gh api --paginate "repos/$GH_REPO/actions/runs/$1/jobs?per_page=100" \
    --jq '.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled")
    | "\(.id) \(if .conclusion != "cancelled" then .conclusion elif any(.steps[]; .conclusion == "failure") then "failure"
      elif .steps == [] then "waiting" else .conclusion end) - [\(.name)](\(.html_url))"') || return 1
  while read -r id conclusion line; do
    [[ -n $id ]] || continue
    if [[ $conclusion != failure && $conclusion != timed_out ]] && by_hand "$id"; then
      cancelled=1
    elif [[ $conclusion == waiting ]]; then
      waiting+="$line"$'\n'
    else
      red+="$line"$'\n'
    fi
  done <<<"$jobs"
  [[ -n $cancelled ]] || red+=$waiting
}

if ! newer=$(gh api "repos/$GH_REPO/actions/workflows/nightly.yml/runs?branch=main&per_page=100" \
  --jq "[.workflow_runs[] | select((.event == \"schedule\" or .event == \"workflow_dispatch\") and .id > $RUN) | .id] | sort | reverse | .[]"); then
  echo "the newer nightly runs could not be read: the issue is left as it is" >&2
  exit 1
fi
for run in $newer; do
  # GitHub lists the report job once the suites are done.
  ran=
  if ! names=$(gh api --paginate "repos/$GH_REPO/actions/runs/$run/jobs?per_page=100" \
    --jq '.jobs[] | select(.conclusion != "skipped") | .name') ||
    { grep -qxF "Regtest suites (T1)" <<<"$names" && grep -qxF "Report the nightly's result" <<<"$names" && ran=1 && ! red_jobs "$run"; }; then
    echo "the newer nightly run $run could not be read: the issue is left as it is" >&2
    exit 1
  fi
  if [[ -n $ran && ( -n $red || -z $cancelled ) ]]; then
    echo "run $run is newer: nothing reported for this one"
    exit 0
  fi
done

if [[ " $RESULTS " != *" failure "* && " $RESULTS " != *" cancelled "* ]]; then
  "$here/nightly-issue.sh" green "$source" "$what passed: $RUN_URL"
  exit 0
fi

red_jobs "$RUN/attempts/$ATTEMPT" || red="(the failed jobs could not be listed)"$'\n'

if [[ -z $red && -n $cancelled ]]; then
  echo "cancelled by hand before anything failed: nothing reported"
  exit 0
fi
[[ -z $cancelled ]] || red+=$'\n'"The run was then cancelled by hand, so its other jobs have no result."
"$here/nightly-issue.sh" failed "$source" "$what failed: $RUN_URL"$'\n\n'"${red:-(no failed job was listed)}"
