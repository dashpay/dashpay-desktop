#!/usr/bin/env bash
# Tags the day's release candidate: the newest commit of main that passed the full CI suite, as the next vX.Y.Z-rc.N.
# Pushing the tag starts release.yml, which builds, signs and publishes it (docs/release/CHECKLIST.md, "The daily
# candidate").
#
#   ci/release/cut-candidate.sh [--dry-run]     --dry-run says what it would do and writes nothing
#
# It runs every hour from a timer on a machine signed in as an account that may create v* tags (the ruleset
# release-tags); a workflow's own token may not, and a tag pushed with it would start no run. A run does nothing when
#   - a candidate was tagged since the day began (DAY_START, 02:30 UTC: the hosted runners are quietest then, and
#     release.yml's scheduled build at 02:47 then leaves the runners to the tag);
#   - the Release run of the last candidate has not finished;
#   - an open issue is labelled release-hold, which stops stable signing too: the way to pause candidates from GitHub;
#   - no newer commit has a green full CI run yet, or only documentation changed. The next hour tries again.
# Nightly does not hold a candidate back; a stable release still needs it (ci/release/stable-gate.sh).
#
# One open issue, "Nightly failure: the daily candidate", says when the last candidate's Release run failed or hangs,
# when no commit was ready for LATE_HOURS, when main still has the version of a stable release, or when the tag could not
# be pushed. It closes once a day's candidate is built. A machine that is off, or signed out of GitHub,
# cannot report itself.
#
# Needs git (a full-history clone with the remote `origin`), gh, jq and GNU date.
set -euo pipefail

dry=
case ${1:-} in
  --dry-run) dry=1 ;;
  '') ;;
  *) echo "usage: $0 [--dry-run]" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export GH_REPO=${GH_REPO:-dashpay/dashpay-desktop}
now=${NOW:-$(date +%s)}
late_hours=${LATE_HOURS:-12}
source="the daily candidate"

say() { echo "cut-candidate: $*"; }

# Opens the issue or comments on it, unless it already says HEADLINE.
report() {
  local headline=$1 known
  say "$headline"
  [[ -z $dry ]] || return 0
  known=$(gh issue list --state open --label nightly-failure --limit 100 --json title,body,comments \
    --jq ".[] | select(.title == \"Nightly failure: $source\") | .body, .comments[].body")
  [[ $known != *"$headline"* ]] || return 0
  "$here/../github/nightly-issue.sh" failed "$source" "$headline"$'\n\n'"$2"
}

day=$(date -u -d "$(date -u -d "@$now" +%F) ${DAY_START:-02:30}" +%s)
((day <= now)) || day=$((day - 86400))

# GitHub's v* tags, apart from the clone's own: a tag that was never pushed, or was moved, counts for nothing here.
tags=refs/github-tags
git fetch --quiet --no-tags --prune origin '+refs/heads/main:refs/remotes/origin/main' "+refs/tags/v*:$tags/v*"
read -r last tagged < <(git for-each-ref --sort=-creatordate --format='%(refname:lstrip=2) %(creatordate:unix)' "$tags/" |
  grep -E '^v[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+ ')
last_commit=$(git rev-parse "$tags/$last^{commit}")

run=$(gh api "repos/$GH_REPO/actions/workflows/release.yml/runs?event=push&branch=$last&per_page=1" \
  --jq '.workflow_runs[0] // empty | "\(.status) \(.conclusion) \(.html_url)"')
read -r status conclusion url <<<"$run"
if [[ $status != completed ]]; then
  if ((now - tagged >= 86400)); then
    report "The Release run of $last has not finished after a day." \
      "No candidate is tagged until it does. Cancel or re-run it: ${url:-no run was started for the tag}"
  else
    say "the Release run of $last has not finished${url:+: $url}"
  fi
  exit 0
elif [[ $conclusion != success ]]; then
  report "The Release run of $last ended with \"$conclusion\": $url" \
    "Re-run its failed jobs if the cause was the runners. Otherwise fix main; the next candidate gets the next number."
fi

if ((tagged >= day)); then
  say "$last is today's candidate"
  # Only here: on any other path the issue may be about today, and closing it would open a new one every hour.
  [[ -n $dry || $conclusion != success ]] || "$here/../github/nightly-issue.sh" green "$source" "$last was built: $url"
  exit 0
fi

hold=$(gh api "repos/$GH_REPO/issues?labels=release-hold&state=open&per_page=100" --jq 'map("#\(.number)") | join(", ")')
if [[ -n $hold ]]; then
  say "no candidate while an open issue is labelled release-hold: $hold"
  exit 0
fi

# The newest commit on main after the last candidate whose CI run was green and had the full suite: the small suite
# skips the job "Rust tests (Linux)" (ci/github/main-suite.sh). Runs count from the last candidate's commit on, not from
# its tag: a newer commit's run can have started before the tag was made.
since=$(git log -1 --format=%ct "$last_commit")
green=$(gh api --paginate "repos/$GH_REPO/actions/workflows/ci.yml/runs?branch=main&status=success&created=%3E%3D$(date -u -d "@$since" +%FT%TZ)&per_page=100" \
  --jq '.workflow_runs[] | select((.event == "push" or .event == "schedule" or .event == "workflow_dispatch")
    and .head_repository.full_name == env.GH_REPO) | "\(.head_sha) \(.id)"')
commit=
while read -r sha; do
  while read -r id; do
    full=$(gh api "repos/$GH_REPO/actions/runs/$id/jobs?per_page=100" \
      --jq 'any(.jobs[]; .name == "Rust tests (Linux)" and .conclusion == "success")')
    [[ $full != true ]] || { commit=$sha; break 2; }
  done < <(awk -v sha="$sha" '$1 == sha { print $2 }' <<<"$green")
done < <(git rev-list --first-parent "$last_commit..origin/main")

# Ends a run that found nothing to tag. Late in the day it says so on the issue, unless main has nothing new either.
nothing_yet() {
  if ((now - day >= late_hours * 3600)) && ! git diff --quiet "$last_commit" origin/main -- . ':!docs' ':!*.md'; then
    report "No candidate for $(date -u -d "@$day" +%F): $1." \
      "CI on main is red or far behind: https://github.com/$GH_REPO/actions/workflows/ci.yml?query=branch%3Amain"
  else
    say "$1"
  fi
  exit 0
}
[[ -n $commit ]] || nothing_yet "no commit after $last has a green full CI run"
if git diff --quiet "$last_commit" "$commit" -- . ':!docs' ':!*.md'; then
  nothing_yet "only documentation changed between $last and the newest commit with a green full CI run"
fi

version_at() { git show "$1:rust/crates/dw-app/tauri.conf.json" | sed -n 's/^  "version": "\(.*\)",$/\1/p'; }
version=$(version_at "$commit")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { say "no version in tauri.conf.json at $commit" >&2; exit 1; }
if git rev-parse --quiet --verify "$tags/v$version" >/dev/null; then
  [[ $(version_at origin/main) == "$version" ]] || nothing_yet "no commit with main's new version has a green full CI run"
  report "No candidate: main is still $version, which is released." \
    "Merge a version bump (docs/release/CHECKLIST.md, section 2). An installed $version would never take a $version candidate."
  exit 0
fi
n=$(git for-each-ref --format='%(refname)' "$tags/v$version-rc.*" | sed -nE 's/.*-rc\.([0-9]+)$/\1/p' | sort -n | tail -n 1)
if ((${n:-0} >= 998)); then
  report "No candidate: $version already has rc.$n, and phone builds take no higher number (ci/github/mobile-version.sh)." \
    "Merge a version bump (docs/release/CHECKLIST.md, section 2)."
  exit 0
fi
tag="v$version-rc.$((${n:-0} + 1))"

if [[ -n $dry ]]; then
  say "would tag $tag at $commit ($(git log -1 --format=%s "$commit"))"
  exit 0
fi
# -f: GitHub has no such tag, so one in this clone is left over from a run that was cut off.
if ! git tag -f -a "$tag" "$commit" -m "DashPay Desktop ${tag#v}" || ! git push --quiet origin "refs/tags/$tag"; then
  report "$tag could not be tagged and pushed." \
    "The machine that runs ci/release/cut-candidate.sh has the reason in its log. May its account still create v* tags?"
  exit 1
fi
say "tagged $tag at $commit"
