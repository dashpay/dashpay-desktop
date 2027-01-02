#!/usr/bin/env bash
# A TestFlight upload, a release tag's Release run or a candidate's start on macOS, when GitHub had no free machine for one of its jobs. GitHub then drops
# the job before any step of it ran, and nothing starts it again. A run can only be repeated once it has ended, so this takes
# two workflows:
#
#   ios-testflight-again.sh check                 ios-testflight.yml, release.yml and macos-start.yml (again): writes dropped and
#                                                 again to $GITHUB_OUTPUT.
#                                                 again=true: it has started ios-testflight-again.yml for this run;
#                                                 if it could not, the report still says that the job was dropped.
#   ios-testflight-again.sh rerun RUN ATTEMPT     ios-testflight-again.yml: waits for the run's end and repeats its failed jobs
#
# Only a run whose every unsuccessful job was dropped is repeated, and only up to TRIES attempts in all. A job that ran and
# failed, ran out of time or was cancelled by a person is never repeated, and neither is an attempt of a Release run that published: a
# candidate goes out without a phone app or a Flatpak whose job did not succeed. Needs gh (GH_TOKEN with actions: write and
# checks: read), jq and GITHUB_REPOSITORY.
set -euo pipefail
TRIES=5
repo=repos/${GITHUB_REPOSITORY:?}

ask() {
  local answer try
  for try in 1 2 3; do
    # On an error gh prints GitHub's answer to stdout, --jq or not.
    if answer=$(gh api "$@"); then
      printf '%s\n' "$answer"
      return
    fi
    [[ $try == 3 ]] || sleep "${RETRY_SECONDS:-10}"
  done
  return 1
}

# Did GitHub drop every job of the attempt that did not succeed, and at least one? Without an answer the script ends.
dropped() {
  local jobs ids id notes
  jobs=$(ask "$repo/actions/runs/$1/attempts/$2/jobs?per_page=100") || exit 1
  ! jq -e 'any(.jobs[]; (.name | startswith("Publish (")) and .conclusion == "success")' <<<"$jobs" >/dev/null || return 1
  # The jobs that look after a dropped one are still running or did not have to run.
  ids=$(jq -r '.jobs[] | select(.status == "completed" and (.conclusion | IN("success", "skipped") | not))
    | if .conclusion == "cancelled" and (.runner_id // 0) == 0 and (.steps | length) == 0 then .id else "ran" end' <<<"$jobs") || exit 1
  [[ -n "$ids" && "$ids" != *ran* ]] || return 1
  for id in $ids; do
    notes=$(ask "$repo/check-runs/$id/annotations") || exit 1
    jq -e 'any(.[]; .message | test("not acquired by Runner"))' <<<"$notes" >/dev/null || return 1
  done
}

case ${1:-} in
check)
  run=${GITHUB_RUN_ID:?} attempt=${GITHUB_RUN_ATTEMPT:?} dropped=false again=false
  if dropped "$run" "$attempt"; then
    dropped=true
    if ((attempt >= TRIES)); then
      echo "- GitHub had no free machine for a job, $TRIES times. It is not started again." >> "$GITHUB_STEP_SUMMARY"
    elif gh workflow run ios-testflight-again.yml -R "$GITHUB_REPOSITORY" --ref main \
      -f run="$run" -f attempt="$attempt" -f subject="${SUBJECT:?}" -f event="${REPEAT_AS:-${GITHUB_EVENT_NAME:?}}"; then
      again=true
      echo "- GitHub had no free machine for a job (attempt $attempt of $TRIES). It is started again." >> "$GITHUB_STEP_SUMMARY"
    else
      echo "::error::GitHub had no free machine for a job, and ios-testflight-again.yml could not be started"
    fi
  fi
  printf '%s\n' "dropped=$dropped" "again=$again" >> "$GITHUB_OUTPUT"
  ;;
rerun)
  run=${2:?run id} attempt=${3:?attempt}
  [[ "$run" =~ ^[0-9]+$ && "$attempt" =~ ^[0-9]+$ ]] || { echo "::error::the run and the attempt are numbers"; exit 1; }
  for ((look = 1; ; look++)); do
    state=$(ask "$repo/actions/runs/$run" --jq '"\(.path) \(.run_attempt) \(.status)"')
    read -r path current status <<<"$state"
    [[ "$path" =~ ^\.github/workflows/(ios-testflight|release|macos-start)\.yml$ ]] || { echo "::error::run $run is not an iOS TestFlight, Release or macOS start run"; exit 1; }
    [[ "$current" == "$attempt" ]] || { echo "Nothing to do: the run is at attempt $current already"; exit 0; }
    [[ "$status" != completed ]] || break
    ((look < 80)) || { echo "::error::run $run did not end"; exit 1; }
    sleep "${POLL_SECONDS:-30}"
  done
  ((attempt < TRIES)) || { echo "::error::run $run had its $TRIES attempts"; exit 1; }
  dropped "$run" "$attempt" || { echo "::error::a job of run $run was not dropped by GitHub; look at it before repeating it"; exit 1; }
  if ! gh api -X POST "$repo/actions/runs/$run/rerun-failed-jobs" --silent; then
    # Somebody may have been a moment faster.
    current=$(ask "$repo/actions/runs/$run" --jq .run_attempt)
    ((current > attempt)) || { echo "::error::GitHub did not start run $run again"; exit 1; }
  fi
  echo "Started attempt $((attempt + 1)) of run $run"
  ;;
*) echo "usage: ios-testflight-again.sh check|rerun RUN ATTEMPT" >&2; exit 2 ;;
esac
