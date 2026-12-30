#!/usr/bin/env bash
# Tests ci/github/main-suite.sh (a stand-in for gh serves the runs) and ci/github/fee-bounds.sh (one for cargo).
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
mkdir "$work/bin"
cat > "$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
# gh api [--paginate] <path> --jq <filter>
set -euo pipefail
[[ ! -e $FAKE/down ]] || exit 1
[[ $2 != --paginate ]] || shift
case $2 in
  */jobs\?*) id=${2#*/runs/}; file=$FAKE/jobs-${id%%/*} ;;
  *status=success*) file=$FAKE/tested ;;
  *created=*) file=$FAKE/recent; echo "$2" > "$FAKE/asked" ;;
  *) exit 1 ;;
esac
jq -r "$4" "$file"
EOF
cat > "$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
cat "$FAKE/cargo"
exit "$(cat "$FAKE/cargo-status")"
EOF
chmod +x "$work/bin/"*
export PATH="$work/bin:$PATH" FAKE=$work GITHUB_REPOSITORY=o/r GITHUB_RUN_ATTEMPT=1 GITHUB_RUN_ID=1 GITHUB_SHA=abc

runs() { jq -n --args '{workflow_runs: [$ARGS.positional[] | split(":") | {id: (.[0] | tonumber), event: .[1], conclusion: (if .[2] == "null" then null else .[2] end), run_attempt: (.[3] // "1" | tonumber)}]}' -- "$@"; }
echo '{"jobs":[{"name":"Rust lint (fmt, clippy)","conclusion":"success"},{"name":"Rust tests (Linux)","conclusion":"skipped"}]}' > "$work/small"
echo '{"jobs":[{"name":"Rust tests (Linux), library shard 1 of 3","conclusion":null}]}' > "$work/full"
for id in 1 2 3; do cp "$work/full" "$work/jobs-$id"; done
for id in 11 12; do cp "$work/small" "$work/jobs-$id"; done

suite() { # suite <name> <want> <event> "<runs of the last eight hours>" "<green runs of this commit>"
  local got
  # shellcheck disable=SC2086
  runs $4 > "$work/recent"
  # shellcheck disable=SC2086
  runs $5 > "$work/tested"
  got=$(GITHUB_EVENT_NAME=$3 "$here/main-suite.sh" 2> /dev/null)
  if [[ $got == "$2" ]]; then echo "ok: $1"; else echo "FAIL: $1: expected $2, got $got"; fail=1; fi
}
suite "a push after eight hours without a full run" full push "" ""
asked=$(sed -E 's/.*created=%3E%3D([^&]*).*/\1/' "$work/asked")
hours=$(jq -rn --arg t "$asked" '(now - ($t | fromdate)) / 3600 * 10 | round / 10')
if [[ $hours == 8 ]]; then echo "ok: it reads eight hours of runs"; else echo "FAIL: it reads $hours hours of runs, not 8"; fail=1; fi
suite "only small runs in the last eight hours" full push "11:push:success 12:push:failure" ""
suite "a full run is under way" small push "11:push:success 2:push:null" ""
suite "the last full run passed" small push "2:schedule:success" ""
suite "the last full run failed" full push "2:push:failure" ""
suite "the last full run failed and its fix is under way" small push "3:push:null 2:push:failure" ""
suite "the last full run failed after one that passed" full push "11:push:success 3:push:failure 2:push:success" ""
GITHUB_RUN_ATTEMPT=2 suite "a re-run" full push "2:push:success" ""
suite "the run itself does not count" full push "1:push:null" ""
suite "a cancelled full run does not count" full push "2:push:cancelled" ""
suite "the re-run of the last full run was cancelled" full push "3:push:cancelled:2 2:push:success" ""
suite "the last full run's jobs cannot be read" full push "99:push:failure 2:push:success" ""
suite "a dispatched full run does not count" full push "2:workflow_dispatch:success" ""
suite "the schedule, for a commit that ran only the small suite" full schedule "11:push:success" "11:push:success"
suite "the schedule, for a commit that passed the full suite" small schedule "" "2:push:success"
suite "the schedule, for a commit that passed only a dispatched run" full schedule "" "3:workflow_dispatch:success"
suite "the schedule, soon after another commit's full run" small schedule "2:push:success" ""
touch "$work/down"
suite "a failed lookup on a push" full push "2:push:success" ""
suite "a failed lookup on the schedule" full schedule "" "2:push:success"

ok() { printf 'test platform::%s ... ok\n' "$@"; }
drive=(credit_costs::fee_bound_tests::fee_bound_covers_a_transfer credit_costs::fee_bound_tests::fee_bound_covers_a_top_up
  credit_costs::fee_bound_tests::fee_bound_covers_an_identity_create platform_fund_tests::single_output_asset_lock_funding_fee
  withdrawal::tests::drive_answers::drive_pays_an_owner_key_withdrawal_as_recorded
  credit_costs::fee_bound_tests::fee_bound_covers_a_shield_into_a_new_pool_with_16_inputs
  credit_costs::fee_bound_tests::fee_bound_covers_dashpay_to_core
  credit_costs::fee_bound_tests::fee_bound_covers_a_move_to_dash_wallet_with_1_input
  credit_costs::fee_bound_tests::fee_bound_covers_a_move_to_dash_wallet_with_16_inputs
  credit_costs::fee_bound_tests::fee_bound_covers_dashpay_to_a_new_platform_address
  credit_costs::fee_bound_tests::fee_bound_covers_a_takeover)
fees() { # fees <name> <pass|fail> <cargo's exit status> <cargo's output>
  local got=pass
  echo "$4" > "$work/cargo"
  echo "$3" > "$work/cargo-status"
  "$here/fee-bounds.sh" > /dev/null 2>&1 || got=fail
  if [[ $got == "$2" ]]; then echo "ok: $1"; else echo "FAIL: $1: expected $2, got $got"; fail=1; fi
}
fees "all the Drive tests passed" pass 0 "$(ok "${drive[@]}")"
fees "cargo failed" fail 101 "$(ok "${drive[@]}")"
fees "no test ran" fail 0 "test result: ok. 0 passed"
for i in "${!drive[@]}"; do
  fees "without ${drive[i]##*::}" fail 0 "$(ok "${drive[@]:0:i}" "${drive[@]:i+1}")"
done
fees "as many tests, two of them missing" fail 0 "$(ok "${drive[@]:0:${#drive[@]}-2}" \
  app_connect_tests::disconnect_fee_bound_covers_drives_metered_disable_charge \
  fees::tests::the_asset_lock_fee_bound_covers_every_input_at_its_largest)"
fees "one ignored" fail 0 "$(ok "${drive[@]:0:${#drive[@]}-1}")
test platform::${drive[-1]} ... ignored"
exit "$fail"
