#!/usr/bin/env bash
# Tests ci/github/nightly-decide.sh against a fake gh. No network.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

mkdir -p "$work/bin" "$work/api"
cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == api ]] || exit 4
shift
while [[ $# -gt 0 ]]; do
  case $1 in
    --paginate) shift ;;
    *) break ;;
  esac
done
path=$1; shift
case "$path" in
  "repos/dashpay/dashpay-desktop/actions/workflows/nightly.yml/runs?branch=main&created=%3E%3D2026-12-24&per_page=100")
    cat "$API/today.json"
    ;;
  repos/*/actions/workflows/nightly.yml/runs[?]head_sha=*)
    [[ -f "$API/runs.json" ]] || exit 1
    cat "$API/runs.json"
    ;;
  repos/*/actions/runs/*/jobs*)
    id=${path#repos/*/actions/runs/}
    id=${id%/jobs*}
    [[ -f "$API/jobs-$id.json" ]] || exit 1
    cat "$API/jobs-$id.json"
    ;;
  *) exit 4 ;;
esac
GH
cat > "$work/bin/date" <<'DATE'
#!/usr/bin/env bash
[[ "$*" == "-u +%F" ]] || exit 4
echo 2026-12-24
DATE
chmod +x "$work/bin/gh" "$work/bin/date"

reset_api() { rm -rf "$work/api"; mkdir -p "$work/api"; echo '{"workflow_runs":[]}' | tee "$work/api/runs.json" > "$work/api/today.json"; }
add_today() { # add_today ID EVENT STATUS CONCLUSION [BRANCH]: a run of another commit, created today
  jq --argjson id "$1" --arg e "$2" --arg s "$3" --arg c "$4" --arg b "${5:-main}" \
    '.workflow_runs += [{id:$id, event:$e, status:$s, conclusion:(if $c == "null" then null else $c end), head_branch:$b}]' \
    "$work/api/today.json" > "$work/api/r.tmp" && mv "$work/api/r.tmp" "$work/api/today.json"
}
add_run() {
  # add_run ID EVENT STATUS CONCLUSION CREATED
  jq --argjson id "$1" --arg e "$2" --arg s "$3" --arg c "$4" --arg t "$5" \
    '.workflow_runs += [{id:$id, event:$e, status:$s, conclusion:(if $c == "null" then null else $c end), created_at:$t, html_url:("https://example/runs/" + ($id|tostring))}]' \
    "$work/api/runs.json" > "$work/api/r.tmp" && mv "$work/api/r.tmp" "$work/api/runs.json"
}

write_full_jobs() {
  local id=$1
  cat > "$work/api/jobs-$id.json" <<'JSON'
{"jobs":[
  {"name":"Regtest suites (T1)","status":"completed","conclusion":"success"},
  {"name":"Release check (MG-04b, mix-shield, invite_create_gate)","status":"completed","conclusion":"success"},
  {"name":"Platform fee bounds","status":"completed","conclusion":"success"},
  {"name":"Fuzz the untrusted-input parsers (H-02)","status":"completed","conclusion":"success"},
  {"name":"Kill -9 matrix (H-03), shielded prover warm-up (E0-12)","status":"completed","conclusion":"success"},
  {"name":"UI tests (Playwright WebKit, visual), shard 1 of 3","status":"completed","conclusion":"success"},
  {"name":"UI tests (Playwright WebKit, visual), shard 2 of 3","status":"completed","conclusion":"success"},
  {"name":"UI tests (Playwright WebKit, visual), shard 3 of 3","status":"completed","conclusion":"success"},
  {"name":"Phone UI tests / shard 1 of 18","status":"completed","conclusion":"success"},
  {"name":"Phone UI tests / shard 2 of 18","status":"completed","conclusion":"success"},
  {"name":"Tauri E2E against dashd (onboarding, settings, tools)","status":"completed","conclusion":"success"},
  {"name":"Deep links (linux)","status":"completed","conclusion":"success"},
  {"name":"Deep links (macos)","status":"completed","conclusion":"success"},
  {"name":"Deep links (windows)","status":"completed","conclusion":"success"},
  {"name":"macOS (engine)","status":"completed","conclusion":"success"},
  {"name":"Windows (engine)","status":"completed","conclusion":"success"},
  {"name":"Report the nightly's result","status":"completed","conclusion":"skipped"}
]}
JSON
}

write_skipped_jobs() {
  local id=$1
  cat > "$work/api/jobs-$id.json" <<'JSON'
{"jobs":[
  {"name":"Skip if this commit already passed Nightly, or main had today's","status":"completed","conclusion":"success"},
  {"name":"Regtest suites (T1)","status":"completed","conclusion":"skipped"}
]}
JSON
}

run_decide() {
  : > "$work/out"
  PATH="$work/bin:$PATH" API="$work/api" GH_TOKEN=t GH_REPO=dashpay/dashpay-desktop \
    GITHUB_SHA=0123456789abcdef0123456789abcdef01234567 GITHUB_RUN_ID=999 \
    GITHUB_EVENT_NAME="${EVENT:-workflow_dispatch}" GITHUB_RUN_ATTEMPT="${ATTEMPT:-1}" FORCE="${FORCE:-false}" GITHUB_OUTPUT="$work/out" \
    "$here/nightly-decide.sh" > "$work/log" 2>&1 || { echo error; return; }
  sed -n 's/^run=//p; s/^today=true$/today/p' "$work/out" | paste -sd ' '
}

expect() {
  local name=$1 want=$2 got
  got=$(run_decide)
  if [[ "$got" == "$want" ]]; then
    echo "ok: $name"
  else
    echo "FAIL: $name: expected $want, got $got"
    cat "$work/log"
    fail=1
  fi
}

reset_api
expect "no prior runs -> runs" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
expect "verified full green prior run -> skips" false

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
FORCE=true expect "force=true overrides prior green run" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
ATTEMPT=2 expect "rerun attempt > 1 overrides prior green run" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
add_run 11 schedule completed success "2026-12-24T05:17:00Z"
write_full_jobs 10
write_skipped_jobs 11
expect "chain of skipped green over full green -> skips" false

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
add_run 11 schedule completed failure "2026-12-24T05:17:00Z"
write_full_jobs 10
expect "newer failure after older green -> runs" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
add_run 11 schedule in_progress null "2026-12-24T05:17:00Z"
write_full_jobs 10
expect "newer in-progress run after older green -> runs" true

reset_api
add_run 10 workflow_dispatch in_progress null "2026-12-23T18:00:00Z"
expect "in-progress prior run alone -> runs" true

reset_api
add_run 10 workflow_dispatch completed cancelled "2026-12-23T18:00:00Z"
expect "cancelled prior run -> runs" true

reset_api
add_run 10 pull_request completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
expect "pull_request run is ignored -> runs" true

reset_api
add_run 999 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 999
expect "self run is ignored -> runs" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
jq '.jobs |= map(select(.name != "Windows (engine)"))' "$work/api/jobs-10.json" > "$work/api/j.tmp"
mv "$work/api/j.tmp" "$work/api/jobs-10.json"
expect "prior green run missing Windows job -> runs" true

reset_api
add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"
write_full_jobs 10
jq '.jobs |= map(if .name == "Phone UI tests / shard 2 of 18" then .conclusion = "skipped" else . end)' "$work/api/jobs-10.json" > "$work/api/j.tmp"
mv "$work/api/j.tmp" "$work/api/jobs-10.json"
expect "prior green run with skipped Phone UI shard -> runs" true

reset_api
rm -f "$work/api/runs.json"
expect "API failure fails open -> runs" true

reset_api
echo 'not json' > "$work/api/runs.json"
expect "an unreadable answer fails open -> runs" true

# One nightly a day on main: a scheduled run gives way to one that already started.
reset_api; add_today 20 workflow_dispatch completed failure; write_full_jobs 20
EVENT=schedule expect "scheduled, after today's nightly by hand, red or green -> skips" "today false"
EVENT=workflow_dispatch expect "by hand, after today's nightly -> runs" true
EVENT=schedule ATTEMPT=2 expect "a scheduled run that somebody re-ran -> runs" true

reset_api; add_today 20 workflow_dispatch in_progress null; write_full_jobs 20
jq '.jobs[0] |= (.status = "in_progress" | .conclusion = null)' "$work/api/jobs-20.json" > "$work/api/j.tmp"; mv "$work/api/j.tmp" "$work/api/jobs-20.json"
EVENT=schedule expect "scheduled, while today's nightly runs -> skips" "today false"
echo '{"jobs":[]}' > "$work/api/jobs-20.json"
EVENT=schedule expect "scheduled, while another has not decided whether to run its suites -> runs" true
echo '{"jobs":[{"name":"Regtest suites (T1)","status":"queued","conclusion":null}]}' > "$work/api/jobs-20.json"
EVENT=schedule expect "scheduled, while the suites of today's nightly wait for a machine -> skips" "today false"

reset_api; add_today 20 schedule completed success; write_full_jobs 20
EVENT=schedule expect "scheduled, after a scheduled one of today -> skips" "today false"

reset_api; add_today 1000 schedule queued null; write_full_jobs 1000
EVENT=schedule expect "scheduled, beside a later scheduled one -> runs" true

reset_api; add_today 20 workflow_dispatch completed cancelled; write_full_jobs 20
EVENT=schedule expect "scheduled, after a cancelled nightly -> runs" true

reset_api; add_today 20 workflow_dispatch completed success; write_skipped_jobs 20
EVENT=schedule expect "scheduled, after one that skipped its suites -> runs" true
echo '{"jobs":[]}' > "$work/api/jobs-20.json"
EVENT=schedule expect "scheduled, after one that ended without its suites -> runs" true
add_today 19 workflow_dispatch completed success; write_full_jobs 19
EVENT=schedule expect "scheduled, after such a one and a real one -> skips" "today false"

reset_api; add_today 20 workflow_dispatch completed success v1.0.3; write_full_jobs 20
add_today 21 pull_request completed success; write_full_jobs 21
add_today 999 schedule in_progress null; write_full_jobs 999
EVENT=schedule expect "scheduled, after a tag's run, a pull request's and itself only -> runs" true

reset_api; rm "$work/api/today.json"
EVENT=schedule expect "today's runs cannot be read -> runs" true
echo 'not json' > "$work/api/today.json"
EVENT=schedule expect "an unreadable list of today's runs -> runs" true
reset_api; add_today 20 workflow_dispatch completed success
EVENT=schedule expect "the jobs of today's nightly cannot be read -> runs" true

reset_api; add_run 10 workflow_dispatch completed success "2026-12-23T18:00:00Z"; write_full_jobs 10
EVENT=schedule expect "scheduled, commit passed yesterday -> skips as passed, not as today's" false

# A renamed job would quietly end the skipping: each name it wants is one of nightly.yml's.
wanted=0
while IFS= read -r name; do
  wanted=$((wanted + 1))
  case $name in
    *", shard "*) name="${name%, shard *}, shard \${{ matrix.shard }} of 3" ;;
    "Deep links ("*) name="Deep links (\${{ matrix.os }})" ;;
  esac
  grep -qxF "    name: $name" "$here/../../.github/workflows/nightly.yml" || { echo "FAIL: nightly.yml has no job named $name"; fail=1; }
done < <(sed -n "/^required_jobs='/,/^]'/s/^  \"\(.*\)\",\{0,1\}$/\1/p" "$here/nightly-decide.sh")
[[ $wanted == 14 ]] || { echo "FAIL: read $wanted required names, not 14"; fail=1; }

[[ $fail == 0 ]] && echo "nightly-decide-test: ok"
exit "$fail"
