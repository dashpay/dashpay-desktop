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
# gh api [--paginate] PATH --jq FILTER, over the JSON files in $F. FILE.2 is a second page, for --paginate only.
page2=
[[ $2 != --paginate ]] || { page2=1; shift; }
case $2 in
  */check-runs/*) f=${2#*/check-runs/}; f=notes-${f%%/*} ;;
  "repos/o/r/actions/workflows/nightly.yml/runs?branch=main&per_page=100") f=runs ;;
  */actions/runs/7/attempts/1/jobs*) f=jobs ;;
  */actions/runs/*/jobs*) f=${2#*/actions/runs/}; f=jobs-${f%%/*} ;;
  *) exit 1 ;;
esac
[[ -f $F/$f ]] || exit 1
[[ -n $page2 && -f $F/$f.2 ]] && page2=$F/$f.2 || page2=
jq -r "$4" "$F/$f" ${page2:+"$page2"}
EOF
chmod +x "$work/bin/gh" "$work/ci/nightly-issue.sh"
export PATH="$work/bin:$PATH" F=$work/f GH_REPO=o/r RUN=7 ATTEMPT=1 RUN_URL=https://x/runs/7 GITHUB_SHA=0123456789abcdef

run() { # run ID EVENT REGTEST REPORT [NOTE]: a run on main, later that day the higher its ID, with the conclusions of two of
  # its jobs ("null": not done, "none": not listed yet) and what GitHub noted on the first
  jq --argjson id "$1" --arg e "$2" '.workflow_runs += [{id: $id, event: $e, created_at: "2026-12-24T\($id + 10):00:00Z"}]' "$F/runs" > "$F/r"; mv "$F/r" "$F/runs"
  jq -n --argjson id "$1" --arg a "$3" --arg b "$4" '{jobs: [{id: ($id * 100), name: "Regtest suites (T1)", conclusion: $a, steps: [{}]},
    {id: ($id * 100 + 1), name: "Report the nightly\u0027s result", conclusion: $b, steps: [{}]}]
    | map(select(.conclusion != "none") | .conclusion |= if . == "null" then null else . end)}' > "$F/jobs-$1"
  jq -n --arg m "${5:-}" '[{message: $m}]' > "$F/notes-$(($1 * 100))"
}
start() { rm -rf "$F"; mkdir "$F"; echo '{"jobs": []}' > "$F/jobs"; echo '{"workflow_runs": []}' > "$F/runs"; run 7 workflow_dispatch null null; : > "$F/calls"; : > "$F/messages"; n=0; }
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

start; job a failure; run 6 schedule failure success; run 8 schedule skipped skipped
expect "a newer run that skipped its suites, and an older one, do not silence this night" "failed [a]" "failure"
start; job a success; run 8 schedule skipped success
expect "nor keep its green from closing the issue" "green " "success"
for event in schedule workflow_dispatch; do
  start; job a success; run 8 "$event" failure success
  expect "a newer $event night that failed keeps an older green one from closing the issue" "" "success"
  start; job a failure; run 8 "$event" success null
  expect "a newer $event night whose suites passed keeps an older one from opening it" "" "failure"
  start; job a failure; run 8 "$event" cancelled success "$hand"
  expect "a newer $event night cancelled by hand before anything failed does not" "failed [a]" "failure"
  start; job a failure; run 8 "$event" null none
  expect "nor one that still runs: it reports after this one" "failed [a]" "failure"
done
start; job a failure; run 8 schedule none none
expect "nor one that has not decided yet" "failed [a]" "failure"
start; job a success; run 8 schedule cancelled success "$late"
expect "a newer night that ran out of time counts" "" "success"
start; job a success; run 8 schedule cancelled success "$hand"
jq '.jobs += [{id: 899, name: "b", conclusion: "failure", steps: [{}]}]' "$F/jobs-8" > "$F/j"; mv "$F/j" "$F/jobs-8"
expect "and one cancelled by hand after a job had failed" "" "success"
start; job a failure; run 8 schedule cancelled success "$hand"; run 9 schedule skipped skipped; run 10 workflow_dispatch null none; run 5 schedule success success
expect "several such newer ones together do not silence this night" "failed [a]" "failure"
start; job a failure; run 8 schedule success success; run 9 schedule skipped skipped
expect "one that counts, behind one that does not, does" "" "failure"
start; job a failure; run 8 schedule success success
jq '.jobs |= .[1:]' "$F/jobs-8" > "$F/jobs-8.2"; jq '.jobs |= .[:1]' "$F/jobs-8" > "$F/j"; mv "$F/j" "$F/jobs-8"
expect "one that counts does so too when its report job is on the second page" "" "failure"
start; job a failure; run 8 pull_request success success
expect "a pull request's run does not" "failed [a]" "failure"
start; job a failure; rm "$F/runs"
expect "when the runs cannot be read, the issue is left as it is" "error" "failure"
start; job a failure; run 8 schedule success success; rm "$F/jobs-8"
expect "and so when the jobs of a newer one cannot" "error" "failure"

# Renamed in nightly.yml, a job this looks for would no longer be found, and no newer night would count.
for name in "Regtest suites (T1)" "Report the nightly's result"; do
  if ! grep -qF "\"$name\"" "$here/nightly-result.sh" || ! grep -qxF "    name: $name" "$here/../../.github/workflows/nightly.yml"; then
    echo "FAIL: nightly-result.sh and nightly.yml do not both name the job $name"; fail=1
  fi
done
exit "$fail"
