#!/usr/bin/env bash
# Tests how scripts/fuzz.sh runs its targets at once, with a stand-in for cargo.
set -euo pipefail
script=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/scripts/fuzz.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
export FAKE=$work
cat > "$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
case " $* " in
  *" fuzz list "*) printf '%s\n' a b c d e ;;
  *" fuzz run "*)
    while [[ $1 != --codegen-units ]]; do shift; done
    target=$3
    echo "+ $target" >> "$FAKE/events"
    echo $$ > "$FAKE/pid-$target"
    # Until as many have started as are to run at once; then a moment for one too many to start.
    for ((i = 0; i < 600 && $(grep -c "^+" "$FAKE/events") < ${DW_FUZZ_JOBS:-1}; i++)); do sleep 0.1; done
    sleep "${FAKE_SECONDS:-0.5}"
    echo "- $target" >> "$FAKE/events"
    echo "stat::number_of_executed_units: 7"
    [[ $target != "${FAKE_FINDS:-}" ]]
    ;;
esac
EOF
chmod +x "$work/bin/cargo"
export PATH="$work/bin:$PATH"
check() { if [[ $2 == "$3" ]]; then echo "ok: $1"; else echo "FAIL: $1: got '$2', not '$3'"; exit 1; fi; }
most() { awk '$1 == "+" { n++ } $1 == "-" { n-- } n > most { most = n } END { print most }' "$work/events"; }
run() { rc=0; : > "$work/events"; out=$("$script" "$work/run" 1 2>&1) || rc=$?; }

run
check "one target at a time by default" "$rc $(most) $(grep -c clean <<< "$out")" "0 1 5"
export DW_FUZZ_JOBS=3
run
check "DW_FUZZ_JOBS targets at once, every one of them" "$rc $(most) $(grep -c clean <<< "$out")" "0 3 5"
FAKE_FINDS=a run
check "a finding fails the run after the others ran" "$rc $(grep -c 'FOUND SOMETHING' <<< "$out") $(grep -c clean <<< "$out")" "1 1 4"
for bad in 0 x 03 9223372036854775808; do
  DW_FUZZ_JOBS=$bad run
  check "DW_FUZZ_JOBS=$bad is refused" "$rc $(wc -l < "$work/events" | tr -d ' ')" "2 0"
done

rm -f "$work"/pid-*
: > "$work/events"
FAKE_SECONDS=30 "$script" "$work/run" 1 > /dev/null 2>&1 &
pid=$!
for _ in {1..600}; do
  [[ -s $work/pid-a && -s $work/pid-b && -s $work/pid-c ]] && break
  kill -0 "$pid" 2> /dev/null || break
  sleep 0.1
done
check "three fuzzers started" "$(cat "$work"/pid-[abc] 2> /dev/null | wc -l | tr -d ' ')" 3
kill -TERM "$pid"
rc=0
wait "$pid" || rc=$?
check "a terminated run ends" "$rc" 143
for _ in {1..100}; do
  left=0
  for file in "$work"/pid-*; do if kill -0 "$(cat "$file")" 2> /dev/null; then left=$((left + 1)); fi; done
  ((left > 0)) || break
  sleep 0.1
done
check "and its fuzzers with it" "$left" 0
