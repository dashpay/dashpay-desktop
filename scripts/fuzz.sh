#!/usr/bin/env bash
# Fuzz the parsers of untrusted input with libFuzzer (H-02; docs/ci.md,
# "Fuzzing"): build rust/fuzz's targets once, seed each target from the test
# vectors, and run each for a time budget.
#
#   scripts/fuzz.sh <work dir> <seconds per target> [target...]
#
# With no target named, every target of rust/fuzz runs. Under <work dir>:
#   corpus/<target>/     the corpus libFuzzer grows; reuse it across runs
#   seeds/<target>/      the seeds, rewritten each run
#   artifacts/<target>/  what a run found: crash-*, timeout-*, oom-*, leak-*
#   logs/<target>.log    each run's output, ending with its stats
#
# Needs cargo-fuzz and a nightly toolchain. Env: DW_FUZZ_TOOLCHAIN (default
# nightly-2026-10-09), DW_FUZZ_TIMEOUT (seconds one input may take, default
# 30), DW_FUZZ_RSS_MB (memory limit, default 4096), DW_FUZZ_JOBS (targets that
# run at once, default 1; each takes one CPU). Exits 1 when a target found
# something, after running the others.
set -euo pipefail

if [ $# -lt 2 ]; then
  sed -n '2,19p' "$0" >&2
  exit 2
fi

case "$2" in
  '' | *[!0-9]* | 0*)
    echo "seconds per target must be a positive whole number, not '$2'" >&2
    exit 2
    ;;
esac

at_once="${DW_FUZZ_JOBS:-1}"
case "$at_once" in
  *[!0-9]* | 0*)
    echo "DW_FUZZ_JOBS must be a positive whole number, not '$at_once'" >&2
    exit 2
    ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$1"
work="$(cd "$1" && pwd)"
seconds="$2"
shift 2
toolchain="${DW_FUZZ_TOOLCHAIN:-nightly-2026-10-09}"

cd "$ROOT/rust"
# Thin LTO over the platform tree makes the instrumented build much slower
# and finds nothing more.
export CARGO_PROFILE_RELEASE_LTO=false
fuzz=(cargo "+$toolchain" fuzz)
opts=(--fuzz-dir fuzz --target-dir target/fuzz --features libfuzzer,engine --codegen-units 16)

listing="$("${fuzz[@]}" list --fuzz-dir fuzz)"
known=()
while IFS= read -r line; do
  [ -n "$line" ] && known+=("$line")
done <<<"$listing"
if [ "${#known[@]}" -eq 0 ]; then
  echo "cargo fuzz list found no targets" >&2
  exit 2
fi

if [ $# -gt 0 ]; then
  targets=("$@")
  for target in "${targets[@]}"; do
    found=0
    for name in "${known[@]}"; do
      [ "$name" = "$target" ] && found=1
    done
    if [ "$found" -eq 0 ]; then
      echo "no fuzz target '$target' (targets: ${known[*]})" >&2
      exit 2
    fi
  done
else
  targets=("${known[@]}")
fi

"${fuzz[@]}" build "${opts[@]}"
cargo run -p dw-fuzz --features engine --example write_seeds --locked -- "$work/seeds"

mkdir -p "$work/logs"
fuzz_one() {
  local target=$1 log="$work/logs/$1.log" runs
  mkdir -p "$work/corpus/$target" "$work/artifacts/$target"
  if "${fuzz[@]}" run "${opts[@]}" "$target" "$work/corpus/$target" "$work/seeds/$target" -- \
    -max_total_time="$seconds" \
    -timeout="${DW_FUZZ_TIMEOUT:-30}" \
    -rss_limit_mb="${DW_FUZZ_RSS_MB:-4096}" \
    -print_final_stats=1 \
    -artifact_prefix="$work/artifacts/$target/" >"$log" 2>&1; then
    runs="$(grep -o 'stat::number_of_executed_units: *[0-9]*' "$log" | grep -o '[0-9]*$' || true)"
    echo "$target: clean, ${runs:-?} inputs in ${seconds}s, corpus $(find "$work/corpus/$target" -type f | wc -l)"
  else
    echo "$target: FOUND SOMETHING (artifacts/$target/)"
    tail -n 80 "$log"
    return 1
  fi
}

# Each target gets a process group of its own, so that an interrupted run ends its fuzzer too.
set -m
pids=()
stop() {
  local pid
  for pid in ${pids[@]+"${pids[@]}"}; do kill -TERM -- "-$pid" 2>/dev/null || true; done
}
trap stop EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
for target in "${targets[@]}"; do
  while (($(jobs -rp | wc -l) >= at_once)); do sleep 1; done
  fuzz_one "$target" &
  pids+=($!)
done
status=0
for pid in "${pids[@]}"; do
  wait "$pid" || status=1
done
exit "$status"
