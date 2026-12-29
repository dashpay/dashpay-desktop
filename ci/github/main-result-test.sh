#!/usr/bin/env bash
# Tests ci/github/main-result.sh in a throwaway repository, with stand-ins for gh and nightly-issue.sh. No network.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
mkdir -p "$work/bin" "$work/ci"
cp "$here/main-result.sh" "$work/ci/"
cat > "$work/ci/nightly-issue.sh" <<'EOF'
#!/usr/bin/env bash
echo "$1 $(grep -oE 'runs/[0-9]+' <<< "$3" | head -n 1)" >> "$F/calls"
echo "$3" >> "$F/messages"
EOF
cat > "$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
# gh api [--paginate] PATH --jq FILTER and gh issue list … --jq FILTER, over the JSON files in $F.
if [[ $1 == issue ]]; then exec jq -r "${!#}" "$F/issues"; fi
[[ $2 != --paginate ]] || shift
case $2 in
  */check-runs/*) f=${2#*/check-runs/}; f=notes-${f%%/*} ;;
  */attempts/*) f=${2#*/runs/}; f=jobs-${f%%/*} ;;
  *event=push*) f=tags ;;
  *) f=runs ;;
esac
[[ -f $F/$f ]] || exit 1
jq -r "$4" "$F/$f"
EOF
chmod +x "$work/bin/gh" "$work/ci/nightly-issue.sh"
export PATH="$work/bin:$PATH" F=$work/f GH_REPO=o/r WORKFLOW=1 GITHUB_SERVER_URL=https://github.invalid

# commit-tree reads no configuration but the identity, so the developer's own settings do not matter.
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
git init -q "$work/repo"
cd "$work/repo"
tree=$(git mktree < /dev/null)
old=$(git commit-tree "$tree" -m "the green merge")
new=$(git commit-tree "$tree" -p "$old" -m "the merge that broke it")
git update-ref HEAD "$new"

job() { jq -n --arg n "$1" --arg c "$2" '{name: $n, conclusion: $c, html_url: "job"}'; }
# run ID KIND CONCLUSION [ATTEMPT]: a run of CI's full or small suite, one that ran nothing, or a Release run. A higher
# id is newer; the conclusion null is a run under way.
run() {
  local event=push sha=$new lint=$3 tests=$3
  [[ $1 -gt 1 ]] || sha=$old
  case $2 in
    full) ;;
    small) tests=skipped ;;
    nothing) event=schedule lint=skipped tests=skipped ;;
  esac
  { job "Rust lint (fmt, clippy)" "$lint"; job "Rust tests (Linux)" "$tests"; job SHA256SUMS "$tests"; } | jq -s '{jobs: .}' > "$F/jobs-$1"
  jq -n --argjson id "$1" --arg e "$event" --arg s "$sha" --arg c "$3" --argjson a "${4:-1}" '{id: $id, run_attempt: $a, head_sha: $s, head_branch: "main",
    event: $e, conclusion: (if $c == "null" then null else $c end), html_url: "https://x/runs/\($id)", created_at: "2026-01-01T00:00:0\($id)Z"}' >> "$F/list"
}
known() { # known RUN: the open issue already names it
  jq -n --arg b "CI on main at ${new:0:8} failed: https://x/runs/$1" '[{title: "Nightly failure: CI on main", body: "x", comments: [{body: $b}]}]' > "$F/issues"
}
start() { rm -rf "$F"; mkdir "$F"; echo '[]' > "$F/issues"; echo '{"workflow_runs": []}' > "$F/tags"; : > "$F/list"; : > "$F/calls"; }
expect() { # expect NAME CALLS [WORKFLOW]
  local got
  jq -s '{workflow_runs: .}' "$F/list" > "$F/runs"
  NAME=${3:-CI} "$work/ci/main-result.sh" > "$work/out" 2>&1 || echo error >> "$F/calls"
  got=$(paste -sd, "$F/calls")
  if [[ $got == "$2" ]]; then echo "ok: $1"; else echo "FAIL: $1: expected '$2', got '$got'"; sed 's/^/  | /' "$work/out"; fail=1; fi
}

start; run 1 full success
expect "a green full run closes the issue" "green runs/1"
start; run 1 full success; run 2 full failure
expect "a red full run is reported" "failed runs/2"
if grep -q "Merged since the last green run (${old:0:8}" "$F/messages" && grep -q "^- .* the merge that broke it$" "$F/messages" &&
  ! grep -q "^- .* the green merge$" "$F/messages"; then echo "ok: the message names the batch"; else echo "FAIL: the message names the batch"; fail=1; fi
start; run 1 full success; run 2 full failure; run 3 small success; known 9
expect "a small green run closes nothing, and an unreported red one behind it is reported" "failed runs/2"
start; run 1 full success; run 2 full failure; run 3 small success; known 2
expect "a red run already on the issue is not reported again" ""
start; run 1 full success; run 2 full failure; run 3 nothing success; known 2
expect "a scheduled run that ran nothing closes nothing" ""
start; run 1 full success; run 2 full failure; run 3 small failure; known 3
expect "a red full run behind a reported small one is reported" "failed runs/2"
start; run 1 full success; run 2 full failure; run 3 small failure
expect "two red runs are both reported, the older first" "failed runs/2,failed runs/3"
start; run 1 full success; run 2 small failure
expect "a red small run is reported" "failed runs/2"
start; run 1 full success; run 2 small failure; run 3 small success; known 2
expect "a small run that passes after a red small one closes the issue" "green runs/1"
start; run 1 full failure; run 2 full success; known 1
expect "a green full run after a red one closes the issue" "green runs/2"
start; run 1 full success; run 2 full cancelled
expect "a cancelled run that found nothing is no result" "green runs/1"
start; run 1 full success; run 2 full cancelled; jq '.jobs[0].conclusion = "failure"' "$F/jobs-2" > "$F/j"; mv "$F/j" "$F/jobs-2"
expect "a cancelled run with a failed job is red" "failed runs/2"
start; run 1 full success; run 2 full cancelled; jq '.jobs[1].conclusion = "failure"' "$F/jobs-2" > "$F/j"; mv "$F/j" "$F/jobs-2"
expect "a cancelled run whose summary job is red found nothing" "green runs/1"
start; run 1 full success; run 2 full cancelled
jq '.jobs[1].conclusion = "failure" | .jobs += [{name: "Playwright / report", conclusion: "failure"}, {name: "UI tests (Playwright, axe)", conclusion: "failure"}]' \
  "$F/jobs-2" > "$F/j"; mv "$F/j" "$F/jobs-2"
expect "nor does one whose every summary job is red" "green runs/1"
start; run 1 full success; run 2 full cancelled; jq '.jobs[0].steps = [{conclusion: "failure"}]' "$F/jobs-2" > "$F/j"; mv "$F/j" "$F/jobs-2"
expect "a cancelled run with a failed step in a cancelled job is red" "failed runs/2"
late() { # late NOTE: run 2 was cancelled, and its Playwright shard stopped after an hour with this note
  start; run 1 full success; run 2 full cancelled
  jq '.jobs = [{id: 9, name: "Playwright / shard 2 of 4", conclusion: "cancelled", started_at: "2026-01-01T00:00:00Z", completed_at: "2026-01-01T01:00:05Z"},
    {name: "Playwright / report", conclusion: "failure"}, {name: "UI tests (Playwright, axe)", conclusion: "failure"}]' "$F/jobs-2" > "$F/j"
  mv "$F/j" "$F/jobs-2"; jq -n --arg m "$1" '[{message: $m}]' > "$F/notes-9"
}
late "The job has exceeded the maximum execution time of 1h0m0s"
expect "a run that ended as cancelled because a job ran out of time is red" "failed runs/2"
if grep -qF -- '- [Playwright / shard 2 of 4](null) (ran out of time)' "$F/messages"; then echo "ok: the issue names that job"
else echo "FAIL: the issue does not name the job that ran out of time"; fail=1; fi
start; run 1 full success; run 2 full cancelled
jq '.jobs = [{id: 9, name: "What this run builds and publishes", conclusion: "cancelled", started_at: "2026-01-01T00:00:00Z", completed_at: "2026-01-01T00:05:02Z"}]' \
  "$F/jobs-2" > "$F/j"; mv "$F/j" "$F/jobs-2"; echo '[{"message": "The job has exceeded the maximum execution time of 5m0s"}]' > "$F/notes-9"
expect "so is one whose only sign is a job with the shortest limit" "failed runs/2"
late "The run was canceled by @somebody."
expect "a long job cancelled by hand is not" "green runs/1"
start; run 1 full success; run 2 full null 2; run 3 small success; known 2
expect "a red full run being re-run keeps the issue open" ""
start; run 1 full success; run 2 full cancelled 2; known 2
expect "cancelling the re-run of a red full run closes nothing" ""
start; run 1 full success; run 2 full cancelled 2; run 3 small success; known 2
expect "nor does a small green run after that" ""
start; run 1 full success; run 2 full cancelled 2; run 3 full success; known 2
expect "a green full run after that does" "green runs/3"
start; run 1 full success; run 2 full null 2; run 3 small failure
expect "a red run is reported beside one being re-run" "failed runs/3"
start; run 1 full null 2; run 2 full success
expect "a re-run older than the last green full run does not matter" "green runs/2"
start; run 1 full success; run 2 full null
expect "a first attempt under way does not matter" "green runs/1"
start; for i in 2 3 4 5 6 7 8; do run "$i" full failure; done
expect "at most the five newest are reported" "failed runs/4,failed runs/5,failed runs/6,failed runs/7,failed runs/8"
start; run 2 small success
expect "no result at all is an error" "error"
start; run 1 full success; run 2 full failure; rm "$F/jobs-2"
expect "jobs that cannot be read are an error" "error"
start; run 1 full success; run 2 nothing success
expect "Release: a deferred nightly is no result" "green runs/1" Release
start; run 1 full success; run 2 small failure
expect "Release: a red run whose SHA256SUMS job was skipped is reported" "failed runs/2" Release
exit "$fail"
