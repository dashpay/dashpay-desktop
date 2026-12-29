#!/usr/bin/env bash
# main-result.yml: opens, updates or closes the red-main issue of one workflow (docs/ci.md, "A red main is a stop").
#
#   main-result.sh    reads GH_REPO, NAME (CI or Release), WORKFLOW (its id or file) and GITHUB_SERVER_URL; needs gh,
#                     jq and a full-history checkout of main
#
# It reads the finished runs on main from the newest back to the last green one that proves main, whichever completion
# started it, so a rerun, a replayed report or a report that replaced a pending one all reconcile the issue with the
# current result. Each red run in between goes on the issue once; without one, the issue is closed. Not a result:
#   - a green run that skipped the proof job: a Release run that release-decide.sh deferred to a tag's run, or a CI run
#     that ran the small suite or nothing;
#   - a cancelled run, unless one of its jobs, or a step of one, had already failed or timed out. The jobs that sum up
#     shards do not count here: they end red when their shards are cancelled;
#   - a red run of CI's small suite that a newer small one passed.
# While a run newer than the last green one is being re-run, or its re-run was cancelled, the issue is not closed: the
# attempt before may have been red, and a new result is still to come.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
source="$NAME on main"
case $NAME in
  Release) proof=SHA256SUMS ;;
  *) proof="Rust tests (Linux)" ;;
esac

finished=$(gh api --paginate "repos/$GH_REPO/actions/workflows/$WORKFLOW/runs?branch=main&per_page=100" \
  --jq '.workflow_runs[] | select((.event == "push" or .event == "schedule")
    and ((.conclusion == null and .run_attempt > 1) or .conclusion == "success" or .conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled"))' | jq -s .)
# A green release tag's run at a commit on main counts as a green Release run on main: a tag's run defers the
# scheduled one, so on a day with a release candidate no scheduled run builds.
if [[ $NAME == Release ]]; then
  tags=$(gh api --paginate "repos/$GH_REPO/actions/workflows/$WORKFLOW/runs?event=push&status=success&per_page=100" \
    --jq '.workflow_runs[] | select(.head_branch | startswith("v"))' | jq -s .)
  onmain=$(jq -r '.[].head_sha' <<<"$tags" | sort -u | while read -r s; do
    if git merge-base --is-ancestor "$s" HEAD 2>/dev/null; then echo "$s"; fi
  done | jq -R . | jq -s .)
  finished=$(jq -s --argjson on "$onmain" '.[0] + [.[1][] | select(.head_sha as $s | $on | index($s))]' <<<"$finished $tags")
fi

# jobs <run> <attempt> <jq condition on a job>: how many of the run's jobs meet it.
jobs() {
  gh api "repos/$GH_REPO/actions/runs/$1/attempts/$2/jobs?per_page=100" --jq "[.jobs[] | select($3)] | length" ||
    { echo "::error::could not list the jobs of $NAME run $1" >&2; return 1; }
}
red='.conclusion == "failure" or .conclusion == "timed_out" or (.conclusion == "cancelled" and any(.steps[]?; .conclusion == "failure"))'

# ran_out <run> <attempt>: a line for each of its cancelled jobs that ran out of time. GitHub ends such a job as
# cancelled, and the run with it when nothing else failed; only its note tells. The shortest limit is five minutes.
ran_out() {
  local ids id line late
  ids=$(gh api "repos/$GH_REPO/actions/runs/$1/attempts/$2/jobs?per_page=100" --jq '.jobs[] | select(.conclusion == "cancelled"
    and .started_at and .completed_at and (.completed_at | fromdate) - (.started_at | fromdate) >= 290)
    | "\(.id) - [\(.name)](\(.html_url)) (ran out of time)"') || return 1
  while read -r id line; do
    [[ -n $id ]] || continue
    late=$(gh api "repos/$GH_REPO/check-runs/$id/annotations?per_page=100" \
      --jq 'any(.[]; .message | startswith("The job has exceeded the maximum execution time"))') || return 1
    [[ $late != true ]] || echo "$line"
  done <<<"$ids"
}

sums='.name == "Rust tests (Linux)" or .name == "Playwright / report" or .name == "UI tests (Playwright, axe)"'

reds=() green='' small_green='' rerunning=''
while read -r run attempt sha conclusion url; do
  if [[ $conclusion == null ]]; then rerunning=$url; continue; fi
  if [[ $conclusion == cancelled ]]; then
    n=$(jobs "$run" "$attempt" "($red) and ($sums | not)")
    late=''
    [[ $n -gt 0 ]] || late=$(ran_out "$run" "$attempt")
    if [[ $n -eq 0 && -z $late ]]; then
      [[ $attempt -eq 1 ]] || rerunning=$url
      continue
    fi
  fi
  proved=$(jobs "$run" "$attempt" ".name == \"$proof\" and .conclusion != \"skipped\"")
  if [[ $conclusion == success ]]; then
    if [[ $proved -gt 0 ]]; then green="$sha $url"; break; fi
    n=$(jobs "$run" "$attempt" '.name == "Rust lint (fmt, clippy)" and .conclusion == "success"')
    [[ $n -eq 0 ]] || small_green=1
    continue
  fi
  if [[ $NAME == CI && $proved -eq 0 && -n $small_green ]]; then continue; fi
  reds=("$run $attempt $sha $url" ${reds[@]+"${reds[@]}"})
done < <(jq -r 'sort_by(.created_at) | reverse | .[:90][] | "\(.id) \(.run_attempt) \(.head_sha) \(.conclusion) \(.html_url)"' <<<"$finished")

if [[ ${#reds[@]} -eq 0 && -n $rerunning ]]; then
  echo "$rerunning was re-run and has no new result: the issue is left as it is"
  exit 0
fi
if [[ ${#reds[@]} -eq 0 ]]; then
  [[ -n $green ]] || { echo "::error::no finished $NAME run with a result on main among the newest 90" >&2; exit 1; }
  read -r sha url <<<"$green"
  "$here/nightly-issue.sh" green "$source" "$source at ${sha:0:8} passed: $url"
  exit 0
fi

known=$(gh issue list --state open --label nightly-failure --limit 100 --json title,body,comments \
  --jq ".[] | select(.title == \"Nightly failure: $source\") | .body, .comments[].body")
# Oldest first, and the newest five at most, should the issue have been closed by hand.
[[ ${#reds[@]} -le 5 ]] || reds=("${reds[@]: -5}")
for entry in "${reds[@]}"; do
  read -r run attempt sha url <<<"$entry"
  what="$source at ${sha:0:8} failed: $url"
  if [[ $known == *"$what"* ]]; then
    echo "$url is already on the open issue"
    continue
  fi
  failed=$(gh api "repos/$GH_REPO/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
    --jq ".jobs[] | select($red) | \"- [\\(.name)](\\(.html_url))\"") || failed="(the failed jobs could not be listed)"
  late=$(ran_out "$run" "$attempt") || late="(the jobs that ran out of time could not be listed)"
  [[ -z $late ]] || failed+=${failed:+$'\n'}$late
  if [[ -z $green ]]; then
    batch="(no green $NAME run on main found)"
  else
    base=${green%% *}
    # First-parent history of main: one line per merge, whether merged, squashed or rebased.
    if ! git merge-base --is-ancestor "$base" "$sha" 2>/dev/null; then
      batch="(the last green run's commit ${base:0:8} is not an ancestor of ${sha:0:8}: the batch could not be listed)"
    elif ! batch=$(git log -n 50 --first-parent --format='- %h %s' "$base..$sha"); then
      batch="(the commits since ${base:0:8} could not be listed)"
    else
      batch="Merged since the last green run (${base:0:8}; up to the 50 most recent, all at $GITHUB_SERVER_URL/$GH_REPO/compare/$base...$sha):"$'\n'"$batch"
    fi
  fi
  "$here/nightly-issue.sh" failed "$source" \
    "$what"$'\n\n'"$failed"$'\n\n'"$batch"$'\n\n'"Fix main before anything else merges: a forward fix on top is fine; a revert is not required."
done
