#!/usr/bin/env bash
# Runs a command up to N times, with a pause that grows, for steps that fail when a download or GitHub has a bad moment. One
# such failure of a release costs an hour or more in the runners' queue. Only for commands that may run twice.
#
#   ci/github/retry.sh N COMMAND [ARGS...]
set -uo pipefail
tries=${1:?}
shift
for ((n = 1; ; n++)); do
  "$@" && exit 0
  rc=$?
  ((n < tries)) || exit "$rc"
  echo "::warning::attempt $n of $tries failed ($rc): $*" >&2
  sleep "$((n * ${DW_RETRY_SECONDS:-15}))"
done
