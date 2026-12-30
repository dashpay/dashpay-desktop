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
  repos/*/actions/workflows/nightly.yml/runs*)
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
chmod +x "$work/bin/gh"

reset_api() { rm -rf "$work/api"; mkdir -p "$work/api"; echo '{"workflow_runs":[]}' > "$work/api/runs.json"; }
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
  {"name":"Skip if this commit already passed Nightly","status":"completed","conclusion":"success"},
  {"name":"Regtest suites (T1)","status":"completed","conclusion":"skipped"}
]}
JSON
}

run_decide() {
  : > "$work/out"
  PATH="$work/bin:$PATH" API="$work/api" GH_TOKEN=t GH_REPO=dashpay/dashpay-desktop \
    GITHUB_SHA=0123456789abcdef0123456789abcdef01234567 GITHUB_RUN_ID=999 \
    GITHUB_RUN_ATTEMPT="${ATTEMPT:-1}" FORCE="${FORCE:-false}" GITHUB_OUTPUT="$work/out" \
    "$here/nightly-decide.sh" > "$work/log" 2>&1 || { echo error; return; }
  sed -n 's/^run=//p' "$work/out"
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
