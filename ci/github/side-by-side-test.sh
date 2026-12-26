#!/usr/bin/env bash
# Tests ci/github/side-by-side.sh.
set -euo pipefail
run=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/side-by-side.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
check() { if [[ $2 == "$3" ]]; then echo "ok: $1"; else echo "FAIL: $1: got '$2', not '$3'"; exit 1; fi; }

# Each waits for the other's file, so one after the other would never end.
rc=0
out=$(timeout 30 "$run" 'touch a; until [[ -e b ]]; do sleep 0.1; done; echo first' 'touch b; until [[ -e a ]]; do sleep 0.1; done; echo second') || rc=$?
check "the commands run at once" "$rc" 0
check "their output is whole and in order" "$(grep -v '^::' <<< "$out" | tr '\n' ' ')" "first second "

rc=0
out=$("$run" 'echo one; exit 3' 'sleep 0.3; echo two; touch ended' 'false | true') || rc=$?
check "a failure fails the run" "$rc" 1
check "the others still end" "$(ls ended)" ended
check "each failure is named, a failed pipe included" "$(grep '^::error::' <<< "$out" | tr '\n' ' ')" \
  "::error::echo one; exit 3 ended 3 ::error::false | true ended 1 "

rc=0
out=$("$run" "kill -9 \$PPID" 'echo fine') || rc=$?
check "a command whose shell was killed fails the run" "$rc" 1

rc=0
"$run" 2> /dev/null || rc=$?
check "no command is a mistake" "$rc" 2
