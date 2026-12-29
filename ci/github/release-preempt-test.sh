#!/usr/bin/env bash
# Tests ci/github/release-preempt.sh against a fake gh that lists runs from a JSON file and records cancels.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

mkdir "$work/bin"
cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
"run list")
  [[ -z "${FAKE_LIST_FAILS:-}" ]] || exit 1
  shift 2
  event= branch=
  while [[ $# -gt 0 ]]; do
    case $1 in
    --event) event=$2; shift ;;
    --branch) branch=$2; shift ;;
    --workflow) [[ $2 == release.yml ]] || exit 3; shift ;;
    --limit | --json) shift ;;
    esac
    shift
  done
  jq --arg e "$event" --arg b "$branch" \
    '[.[] | select(($e == "" or .event == $e) and ($b == "" or .headBranch == $b))]' "$FAKE_RUNS"
  ;;
"run cancel")
  [[ "$3" != "${FAKE_CANCEL_FAILS:-}" ]] || exit 1
  echo "$3" >> "$FAKE_CANCELLED"
  ;;
*) exit 4 ;;
esac
GH
chmod +x "$work/bin/gh"

run() { # run <id> <event> <head> <status>
  printf '{"databaseId":%s,"event":"%s","headBranch":"%s","status":"%s"}' "$@"
}
runs() { local IFS=,; echo "[$*]" > "$work/runs.json"; }

# cancel: prints the cancelled run ids, sorted, space-separated ("error" when the script fails)
cancel() {
  : > "$work/cancelled"
  PATH="$work/bin:$PATH" FAKE_RUNS=$work/runs.json FAKE_CANCELLED=$work/cancelled GITHUB_RUN_ID=100 \
    "$here/release-preempt.sh" cancel > "$work/log" 2>&1 || { echo error; return; }
  sort -n "$work/cancelled" | paste -sd' ' -
}
# defer: prints the defer output ("error" when the script fails)
defer() {
  : > "$work/out"
  PATH="$work/bin:$PATH" FAKE_RUNS=$work/runs.json GITHUB_RUN_ID=100 GITHUB_OUTPUT=$work/out \
    "$here/release-preempt.sh" defer > "$work/log" 2>&1 || { echo error; return; }
  sed -n 's/^defer=//p' "$work/out"
}
check() { # check <name> <want> <got>
  if [[ "$3" == "$2" ]]; then echo "ok: $1"; else echo "FAIL: $1: expected '$2', got '$3'"; cat "$work/log"; fail=1; fi
}

runs "$(run 1 schedule main in_progress)" "$(run 2 schedule main queued)" "$(run 3 schedule main completed)" \
  "$(run 4 workflow_dispatch main waiting)" "$(run 5 workflow_dispatch dw/branch in_progress)" \
  "$(run 6 push v1.0.0-rc.43 in_progress)" "$(run 7 pull_request fix/x in_progress)" "$(run 100 push v1.0.0-rc.44 in_progress)"
check "cancel: unfinished scheduled runs and dispatches on main; never a tag, PR, other-ref dispatch or finished run" \
  "1 2 4" "$(cancel)"
check "defer: a scheduled run defers while another tag run is unfinished" true "$(defer)"

runs "$(run 6 push v1.0.0-rc.43 completed)" "$(run 7 pull_request fix/x in_progress)" "$(run 8 push main in_progress)"
check "defer: no unfinished tag run, no defer (a finished tag, a PR or a branch push do not count)" false "$(defer)"
check "cancel: nothing to cancel" "" "$(cancel)"

runs "$(run 100 push v1.0.0-rc.44 queued)"
check "defer: this run is not a reason to defer itself" false "$(defer)"

runs "$(run 6 push v1.0.0-rc.44 queued)"
check "defer: a queued tag run defers" true "$(defer)"

runs "$(run 1 schedule main in_progress)" "$(run 2 schedule main requested)"
check "cancel: one failed cancel warns and cancels the rest" "2" "$(FAKE_CANCEL_FAILS=1 cancel)"
check "cancel: a run list failure warns and does not fail the tag run" "" "$(FAKE_LIST_FAILS=1 cancel)"
check "defer: a run list failure builds" false "$(FAKE_LIST_FAILS=1 defer)"

if PATH="$work/bin:$PATH" GITHUB_RUN_ID=100 "$here/release-preempt.sh" > /dev/null 2>&1; then
  echo "FAIL: no mode: expected a usage error"; fail=1
else
  echo "ok: no mode is a usage error"
fi

[[ $fail == 0 ]] && echo "release-preempt: ok"
exit "$fail"
