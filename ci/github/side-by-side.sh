#!/usr/bin/env bash
# Runs each argument, a command line, beside the others, then prints each one's output whole, in the order given, with
# its exit code and seconds. Fails when any of them did, after all have ended. Only for commands that write nothing
# another one reads.
#
#   ci/github/side-by-side.sh 'pnpm build' 'pnpm build:fixture'
set -euo pipefail
(($# > 0)) || { sed -n '2,6p' "$0" >&2; exit 2; }
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
pids=()
for command in "$@"; do
  i=${#pids[@]}
  (
    rc=0
    bash -euo pipefail -c "$command" > "$logs/$i" 2>&1 || rc=$?
    echo "$rc $SECONDS" > "$logs/$i.end"
  ) &
  pids+=($!)
done
failed=0
for i in "${!pids[@]}"; do
  wait "${pids[i]}" || true
  n=$((i + 1))
  read -r rc seconds < "$logs/$i.end" || rc=lost seconds='?'
  echo "::group::${!n} (exit $rc, ${seconds} s)"
  cat "$logs/$i"
  echo "::endgroup::"
  [[ $rc == 0 ]] || { echo "::error::${!n} ended $rc"; failed=1; }
done
exit "$failed"
