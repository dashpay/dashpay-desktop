#!/usr/bin/env bash
# Tests ci/github/nightly-result.sh with stand-ins for gh and nightly-issue.sh. No network.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
mkdir -p "$work/bin" "$work/ci"
cp "$here/nightly-result.sh" "$work/ci/"
cat > "$work/ci/nightly-issue.sh" <<'EOF'
#!/usr/bin/env bash
echo "$1 $(grep -oE '\[[a-z0-9]+\]' <<< "$3" | paste -sd ' ')" >> "$F/calls"
echo "$3" >> "$F/messages"
EOF
cat > "$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
# gh api [--paginate] PATH --jq FILTER, over the JSON files in $F.
[[ $2 != --paginate ]] || shift
case $2 in
  */check-runs/*) f=${2#*/check-runs/}; f=notes-${f%%/*} ;;
  "repos/o/r/actions/workflows/nightly.yml/runs?branch=main&per_page=100") f=runs ;;
  *) f=jobs ;;
esac
[[ -f $F/$f ]] || exit 1
jq -r "$4" "$F/$f"
EOF
chmod +x "$work/bin/gh" "$work/ci/nightly-issue.sh"
export PATH="$work/bin:$PATH" F=$work/f GH_REPO=o/r RUN=7 ATTEMPT=1 RUN_URL=https://x/runs/7 GITHUB_SHA=0123456789abcdef

run() { # run ID EVENT TIME: a run on main, in December
  jq --argjson id "$1" --arg e "$2" --arg t "2026-12-$3:00Z" '.workflow_runs += [{id: $id, event: $e, created_at: $t}]' "$F/runs" > "$F/r"
  mv "$F/r" "$F/runs"
}
start() { rm -rf "$F"; mkdir "$F"; echo '{"jobs": []}' > "$F/jobs"; echo '{"workflow_runs": []}' > "$F/runs"; run 7 workflow_dispatch 24T05:45; : > "$F/calls"; : > "$F/messages"; n=0; }
job() { # job NAME CONCLUSION [NOTE]: a job of the night and what GitHub noted on it; the note "none" is one that never started
  n=$((n + 1))
  jq --argjson id "$n" --arg n "$1" --arg c "$2" '.jobs += [{id: $id, name: $n, conclusion: $c, html_url: "u", steps: [{}]}]' "$F/jobs" > "$F/j"
  mv "$F/j" "$F/jobs"
  jq -n --arg m "${3:-Process completed with exit code 1.}" '[{message: $m}, {message: "The operation was canceled."}]' > "$F/notes-$n"
  if [[ ${3:-} == none ]]; then
    jq '.jobs[-1].steps = []' "$F/jobs" > "$F/j"; mv "$F/j" "$F/jobs"; echo '[]' > "$F/notes-$n"
  fi
}
hand="The run was canceled by @somebody."
late="The job has exceeded the maximum execution time of 1h30m0s"
expect() { # expect NAME CALLS RESULTS
  local got
  RESULTS=$3 "$work/ci/nightly-result.sh" > "$work/out" 2>&1 || echo error >> "$F/calls"
  got=$(paste -sd, "$F/calls")
  if [[ $got == "$2" ]]; then echo "ok: $1"; else echo "FAIL: $1: expected '$2', got '$got'"; sed 's/^/  | /' "$work/out"; fail=1; fi
}

start; job a success
expect "a green night closes the issue" "green " "success skipped"
start; job a failure; job b success
expect "a failed job is reported" "failed [a]" "failure success"
start; job a cancelled "$late"
expect "a job that ran out of time is reported" "failed [a]" "cancelled success"
start; job a cancelled "$hand"; job b cancelled "$hand"; job c success
expect "a night cancelled by hand reports nothing and closes nothing" "" "cancelled cancelled success"
start; job a failure; job b cancelled "$hand"; job c cancelled "$late"
expect "after a failure, the jobs cancelled by hand are not listed" "failed [a] [c]" "failure cancelled cancelled"
if grep -q "then cancelled by hand" "$F/messages"; then echo "ok: and the message says so"; else echo "FAIL: and the message says so"; fail=1; fi
start; job a cancelled "$hand"; job b cancelled "$hand"
jq '.jobs[0].steps = [{conclusion: "success"}, {conclusion: "failure"}, {conclusion: "cancelled"}]' "$F/jobs" > "$F/j"; mv "$F/j" "$F/jobs"
expect "a job cancelled by hand after one of its steps had failed is reported" "failed [a]" "cancelled"
start; job a cancelled none; job b cancelled "$hand"
expect "a job that still waited then goes with the ones cancelled by hand" "" "cancelled"
start; job a cancelled none; job b cancelled "$late"
expect "without one, it is reported" "failed [b] [a]" "cancelled"
start; job a cancelled "$hand"; rm "$F/notes-1"
expect "a cancelled job whose notes cannot be read is reported" "failed [a]" "cancelled"
start; rm "$F/jobs"
expect "jobs that cannot be listed are reported so" "failed " "failure"
if grep -q "could not be listed" "$F/messages"; then echo "ok: in words"; else echo "FAIL: in words"; fail=1; fi
start; job a success
expect "a red result without a red job is still reported" "failed " "cancelled"

start; job a failure; run 6 schedule 23T05:17; run 8 schedule 24T13:00
expect "a late scheduled run of the same day does not silence the night it gave way to" "failed [a]" "failure"
start; job a success; run 8 schedule 24T13:00
expect "nor keep its green from closing the issue" "green " "success"
start; job a failure; run 8 schedule 25T05:17
expect "the next night does" "" "failure"
start; job a failure; run 8 workflow_dispatch 24T13:00
expect "and so does a newer one started by hand" "" "failure"
start; job a failure; run 8 pull_request 25T05:17
expect "a pull request's run does not" "failed [a]" "failure"
start; job a failure; echo '{"workflow_runs": []}' > "$F/runs"; run 8 schedule 24T13:00
expect "a night too old to be in the list reports nothing" "" "failure"
start; job a failure; rm "$F/runs"
expect "when the runs cannot be read, the issue is left as it is" "error" "failure"
exit "$fail"
