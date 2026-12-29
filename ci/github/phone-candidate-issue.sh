#!/usr/bin/env bash
# phone-candidate.yml: a release candidate publishes without a phone file whose job failed
# (docs/release/MOBILE-CANDIDATES.md), so one open issue labelled nightly-failure says so until a later candidate has
# both phone apps.
#
#   phone-candidate-issue.sh WORKFLOW_ID      release.yml's id
#
# Reports the newest candidate with a result, whichever run started this one. What testers got is what its release
# holds: a job can pass without a file (no candidate key: nothing is signed), and Publish can fail after it published.
# Needs gh (GH_TOKEN with actions: read, contents: read and issues: write) and GH_REPO.
set -euo pipefail
workflow=${1:?release.yml workflow id}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
source="phone builds of a release candidate"
err=$(mktemp)
trap 'rm -f "$err"' EXIT

# The names of a tag's release files, `null` when it has no release.
files() {
  local names
  # On an error gh prints GitHub's answer to stdout, --jq or not.
  names=$(gh api "repos/$GH_REPO/releases/tags/$1" --jq '[.assets[].name]' 2>"$err") && { echo "$names"; return; }
  grep -q 'HTTP 404' "$err" || { cat "$err" >&2; return 1; }
  echo null
}

# Opens the issue or comments on it, unless it says HEADLINE already: a later run that has no result comes back to this
# one, and a rerun can publish what the first attempt did not.
report() {
  local headline=$1 number
  number=$(gh issue list --state open --label nightly-failure --limit 100 --json number,title |
    jq -r --arg t "Nightly failure: $source" '[.[] | select(.title == $t) | .number][0] // empty')
  if [[ -n "$number" ]] && gh issue view "$number" --json body,comments |
    jq -e --arg h "$headline" '[.body, .comments[].body] | any(test("\\Q" + $h + "\\E(\\s|$)"))' >/dev/null; then
    echo "phone-candidate-issue: issue $number says \"$headline\" already"
  else
    "$here/nightly-issue.sh" failed "$source" "$headline"$'\n\n'"$2"
  fi
}

runs=$(gh api "repos/$GH_REPO/actions/workflows/$workflow/runs?event=push&status=completed&per_page=100" \
  --jq '[.workflow_runs[] | select((.head_branch // "") | test("^v[0-9]+\\.[0-9]+\\.[0-9]+-rc\\.[0-9]+$"))]
    | sort_by(.created_at) | reverse | .[:10][] | "\(.id) \(.head_branch) \(.html_url) \(.conclusion)"')
while read -r run tag url ended; do
  [[ -n "$run" ]] || continue
  # After "Re-run failed jobs" this lists the jobs that were not run again too, with their results.
  phone=$(gh api "repos/$GH_REPO/actions/runs/$run/jobs?per_page=100" \
    --jq '[.jobs[] | select(.name | test("^(Android APK|iOS IPA)")) | {name, conclusion, html_url}]')
  # No phone app was built: a candidate signed through DW_SIGN_RC=1.
  jq -e 'any(.conclusion != "skipped")' <<<"$phone" >/dev/null || continue
  # GitHub reports a job that ran out of time as cancelled.
  failed=$(jq -r '.[] | select(.conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled") | "- [\(.name)](\(.html_url))"' <<<"$phone")
  broke=$(jq 'any(.conclusion == "failure" or .conclusion == "timed_out")' <<<"$phone")
  published=$(files "$tag")
  if [[ "$published" != null ]] &&
    jq -e 'any(endswith("-android-arm64.apk")) and any(endswith("-ios-arm64.ipa"))' <<<"$published" >/dev/null; then
    "$here/nightly-issue.sh" green "$source" "$tag has both phone apps: $url"
    exit 0
  fi
  if [[ "$published" == null ]] && [[ -z "$failed" || ( "$ended" == cancelled && "$broke" == false ) ]]; then
    echo "phone-candidate-issue: $tag published nothing, and no phone job failed; looking at the candidate before it"
    continue
  fi
  if [[ -z "$failed" ]]; then
    echo "phone-candidate-issue: $tag lacks a phone app though no job failed (its notes say why); nothing to report"
    exit 0
  fi
  outcome="was published without a phone app"
  [[ "$published" != null ]] || outcome="lost a phone app (and published nothing)"
  report "$tag $outcome: $url" "These jobs failed or ran out of time:"$'\n\n'"$failed"$'\n\n'"The next candidate published with both phone apps closes this issue."
  exit 0
done <<<"$runs"
echo "phone-candidate-issue: no recent candidate has a result for the phone apps; nothing to report"
