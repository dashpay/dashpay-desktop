#!/usr/bin/env bash
# ci.yml, `changes` and `rust-linux-build`: prints `short=true` when the short jobs that wait for this one should take the
# organization's build pool, else `short=false`, and they run on GitHub-hosted runners (docs/ci.md, "Runners"). GitHub has
# no fallback between runner labels, so the choice is made before the jobs start.
#
# The pool, when three runners are idle beyond the jobs already waiting. Also when it is full, has at least six runners
# up and is still the shorter wait: a pool job that waits behind one more for each runner starts about 20 minutes later
# and then takes about 10 minutes longer, and the organization's 20 hosted Ubuntu runners take about two waiting jobs a
# minute. State that cannot be read, or is over ten minutes old, is no room.
#
#   build-pool.sh        reads BUILD_POOL_STATUS (the status board's CI endpoint); needs curl and jq
set -euo pipefail
pool=dash-x64-build
status=${BUILD_POOL_STATUS:-https://status.testnet.networks.dash.org/api/ci}

# state <url> <jq expression giving a string>
state() {
  curl -fsS --retry 2 --retry-all-errors --connect-timeout 5 --max-time 10 --retry-max-time 30 "$1" | jq -er --arg pool "$pool" "
    if now - (.at | sub(\"\\\\.[0-9]+Z\$\"; \"Z\") | fromdate) > 600 then error(\"stale\") else . end
    | $2"
}

short=false
# shellcheck disable=SC2016 # $pool is jq's
if pools=$(state "$status" '[.pools[] | select((.labels | index($pool)) and (.stale or .draining | not))]
    | "\(map(.online) | add // 0) \(map(.online - .busy) | add // 0)"') &&
  queue=$(state "$status/queue" '.labels
    | "\(map(select(.labels | index($pool)) | .waiting) | add // 0) \(map(select(.labels[0] // "" | startswith("ubuntu-")) | .waiting) | add // 0)"'); then
  # Bash arithmetic runs a command in a string such as a[$(command)], so nothing but numbers from the board gets there,
  # none of them so large that a product overflows.
  [[ "$pools $queue" =~ ^[0-9]{1,6}\ -?[0-9]{1,6}\ [0-9]{1,6}\ [0-9]{1,6}$ ]] || { echo "$pool: its state is not numbers" >&2; echo "short=false"; exit; }
  read -r online idle <<< "$pools"
  read -r waiting hosted <<< "$queue"
  if ((idle - waiting >= 3 || online >= 6 && hosted * online > 20 * online + 40 * waiting)); then short=true; fi
  echo "$pool: $idle of $online idle, $waiting jobs waiting; $hosted waiting for hosted Ubuntu runners" >&2
else
  echo "$pool: its state cannot be read" >&2
fi
echo "short=$short"
