#!/usr/bin/env bash
# GitHub Actions, from rust/: the test jobs of "Rust tests (Linux)" (docs/ci.md, "ci.yml").
#
#   ci/github/rust-tests.sh archive <dir>                    compile the library tests once, for every shard
#   ci/github/rust-tests.sh library <dir> <shard> <shards>   run one shard of them, without a compiler
#   ci/github/rust-tests.sh bindings <dir>                   regenerate the Tauri bindings and compare them
#   ci/github/rust-tests.sh integration                      compile and run the bins' and integration tests
#   ci/github/rust-tests.sh features                         the bins' and integration tests that need a debug feature
#
# CRATES names the packages whose tests run, separated by spaces; empty runs them all. The whole workspace is compiled
# either way: main's Rust cache holds that build, and `-p <package>` resolves other features, which compiles Platform's
# crates again.
set -euo pipefail

packages='all()'
if [[ -n ${CRATES:-} ]]; then
  read -ra crates <<< "$CRATES"
  packages=$(printf '|package(=%s)' "${crates[@]}")
  packages=${packages#|}
fi
# These scan other packages' sources and the renderer for signing, vault, key and network use that must not be there
# (MG-01, DW-E0-03): they run whichever packages changed.
scans='binary(=no_operator_signing) | binary(=engine_only_vault_calls) | binary(=shielded_keyset_in_process) | binary(=mg04b_release_check)'
library_scans='package(=dw-app) & test(/::(phone_reachable_clients_take_the_app_tls|facades_are_covered)$/)'

# Compiles the test targets, and fails when nextest finds other tests in them than Cargo does.
build() {
  cargo nextest run --locked --no-run --workspace "$@"
  ../ci/github/stamp-tauri-generated.sh
  python3 ../ci/github/nextest-inventory.py --workspace "$@"
}

# The tests read files of the checkout they were compiled in: this one, at the same path.
from_archive() {
  local file=$1
  shift
  cargo-nextest nextest run --archive-file "$file" --workspace-remap . "$@"
}

# `--color never` where the output is searched: ci.yml sets CARGO_TERM_COLOR, which colours a pipe too.
case ${1:-} in
  archive)
    build --lib
    cargo nextest archive --locked --workspace --lib --archive-file "$2/library.tar.zst"
    # Without the feature, dw-app's tests prove the self-test's options, commands and grant are absent; with it, that
    # they work (E0-13 D17). Only dw-app is compiled again.
    cargo nextest archive --locked --workspace --lib --features dw-app/selftest -E 'package(=dw-app)' \
      --archive-file "$2/selftest.tar.zst"
    ;;
  library)
    status=0
    for file in library selftest; do
      from_archive "$2/$file.tar.zst" --partition "hash:$3/$4" --no-tests=pass \
        -E "$packages | ($library_scans)" || status=1
    done
    exit "$status"
    ;;
  bindings)
    # E0-13: the TypeScript bindings and the facade coverage table are generated from dw-app.
    generated=(../apps/desktop/src/api/generated ../docs/design/E0-13-facade-coverage.md)
    DW_UPDATE_BINDINGS=1 from_archive "$2/library.tar.zst" --color never -E 'package(=dw-app) & (test(=codegen::tests::bindings_are_current) | test(=coverage::tests::coverage_doc_is_current))' 2>&1 |
      tee "$RUNNER_TEMP/bindings.txt"
    grep -q ' 2 tests run: 2 passed' "$RUNNER_TEMP/bindings.txt"
    git add -N "${generated[@]}"
    git diff --exit-code -- "${generated[@]}"
    ;;
  integration)
    build --bins --test '*'
    cargo nextest run --locked --workspace --bins --test '*' -E "$packages | $scans"
    ;;
  features)
    # Without the features, dwcli has no `coinjoin-test-addresses` and no `invite create`; with them, the commands parse
    # and dw-engine's probe sees the test calls, so the nightly's release leg of mix_shield_release_check isn't vacuous.
    # The table tests read only `invitation-create-test`, the coinjoin tests only `mix-shield-test`, the release check
    # only `test-mix-shield` and link_redaction only `selftest`, so one build serves them all. The nightly runs dwcli's
    # whole suite with each debug feature on its own.
    cargo nextest run --color never --locked --workspace --bin dwcli --test mix_shield_release_check --test link_redaction \
      --features dw-app/selftest,dwcli/invitation-create-test,dwcli/mix-shield-test,dw-engine/test-mix-shield \
      -E 'binary(=mix_shield_release_check) | binary(=link_redaction) | test(/^coinjoin::tests/) | test(=dashpay::tests::the_table_covers_every_dashpay_command) | test(=dashpay::tests::every_command_passes_the_session_grammar) | test(=dashpay::tests::every_command_reports_its_stub_as_a_json_error)' 2>&1 |
      tee "$RUNNER_TEMP/features.txt"
    for test in the_table_covers_every_dashpay_command every_command_passes_the_session_grammar \
      every_command_reports_its_stub_as_a_json_error the_test_calls_are_compiled_only_in_a_debug_feature_build; do
      grep -q "PASS .*$test" "$RUNNER_TEMP/features.txt" || { echo "::error::$test did not run"; exit 1; }
    done
    ;;
  *) sed -n '2,12p' "$0" >&2; exit 2 ;;
esac
