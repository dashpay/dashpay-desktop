#!/usr/bin/env bash
# GitHub Actions, from rust/: the tests that meter what Platform charges with Drive's own storage and compare it
# with the highest fee the app shows (#2687; dw-engine's `fee-meter` feature). Platform does not cap a fee at the
# figure the user confirmed, so a dependency update that raises the real cost must fail here. With them, the address
# Drive pays an owner-key withdrawal to against the app's copy of that rule (#2729).
#
# Each test is checked by name: a filter that matches nothing passes, and `fee_bound_covers` also matches tests that
# need no feature.
set -euo pipefail
tests=(fee_bound_covers_a_transfer fee_bound_covers_a_top_up fee_bound_covers_an_identity_create
  single_output_asset_lock_funding_fee drive_pays_an_owner_key_withdrawal_as_recorded
  fee_bound_covers_a_shield_into_a_new_pool_with_16_inputs
  fee_bound_covers_dashpay_to_core
  fee_bound_covers_a_move_to_dash_wallet_with_1_input
  fee_bound_covers_a_move_to_dash_wallet_with_16_inputs
  fee_bound_covers_dashpay_to_a_new_platform_address
  fee_bound_covers_a_takeover)
out=$(mktemp)
cargo test -p dw-engine --lib --features fee-meter --locked -- "${tests[@]}" | tee "$out"
status=0
for t in "${tests[@]}"; do
  grep -qE "^test (.*::)?$t \.\.\. ok$" "$out" || { echo "::error::fee-bounds: $t did not run and pass"; status=1; }
done
exit "$status"
