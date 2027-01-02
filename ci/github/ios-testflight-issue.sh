#!/usr/bin/env bash
# ios-testflight.yml and macos-start.yml (report): one open issue, "Nightly failure: <source>", for as long as the source fails.
#
#   ios-testflight-issue.sh RESULT SOURCE SUBJECT RUN_URL [FAILED]
#
# RESULT is the job's result, or `dropped`: GitHub had no free machine for a job and it isn't started again. FAILED is what a
# failure means for the SUBJECT. With it, an issue that is open already gets a comment; without it, it gets none.
# Needs gh (GH_TOKEN with issues: write), jq and GH_REPO.
set -euo pipefail
result=${1:?job result}
source=${2:?source}
subject=${3:?subject}
run=${4:?run url}
failed=${5:-did not reach the TestFlight testers}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

if [[ "$result" == success ]]; then
  "$here/nightly-issue.sh" green "$source" "$subject went through: $run"
  exit 0
fi
open=$(gh issue list --state open --label nightly-failure --limit 100 --json title |
  jq --arg t "Nightly failure: $source" 'any(.[]; .title == $t)')
why="The run's summary says why: $run"
[[ "$result" != dropped ]] || why="GitHub had no free machine for one of its jobs and dropped it. \"Re-run failed jobs\" tries again: $run"
[[ "$open" == true && -z "${5:-}" ]] || "$here/nightly-issue.sh" failed "$source" "$subject $failed. $why"
