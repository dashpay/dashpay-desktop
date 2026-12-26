#!/usr/bin/env bash
# What a pull request runs, by its changed files (docs/ci.md, "Pull request checks"): ci.yml's and ui.yml's `changes`
# jobs. Run it on the pull request's merge commit, with its first parent. It prints the jobs' outputs as key=value lines,
# and each file's kind on stderr.
set -euo pipefail
# Restore full per-PR CI on funds paths before RC (11-30) / 1.0: set this to "true".
FUNDS_FULL_SUITE=${FUNDS_FULL_SUITE:-false}
changed=$(mktemp)
trap 'rm -f "$changed"' EXIT

lines() { git diff --no-renames -U0 HEAD^1 HEAD -- "$1" | grep -E '^[-+]' | grep -vE '^(---|\+\+\+) ' || true; }
# A release bump of the app's version moves no pixel.
version_only() { [[ $1 == apps/desktop/package.json ]] && ! grep -qvE '^[-+]  "version": "[^"]*",?$' <<< "$(lines "$1")"; }
# The fee bounds in files that change too often to start the job every time: `Limits` in platform_moves.rs, comments
# left out, and the feature that builds the fee tests.
fee_lines() {
  case $1 in
    rust/crates/dw-engine/src/platform/platform_moves.rs)
      grep -qE '(^|[^A-Za-z0-9_])(metered|bound|band|keep|metered_for|Limits|reserve|shield_fee_reserve_credits)([^A-Za-z0-9_]|$)|_metered_bound|FEE_BAND' \
        <<< "$(lines "$1" | grep -vE '^[-+][[:space:]]*//')" ;;
    rust/crates/dw-engine/Cargo.toml) grep -q 'fee-meter' <<< "$(lines "$1")" ;;
    *) return 1 ;;
  esac
}
# The packages whose tests read a file outside their own directory (docs/ci.md, "Files the Rust tests read").
# pr-jobs-test.sh compares this with the paths the tests name.
readers() {
  case $1 in
    apps/desktop/src/api/generated/* | apps/desktop/src/fixture/handlers.ts) echo dw-app ;;
    apps/desktop/src/fixture/vectors/*) echo dw-app dw-engine ;;
    apps/desktop/src/dashpay/editProfile.ts | docs/contracts/*) echo dw-engine ;;
    apps/desktop/src/i18n/catalog/onboarding.ts) echo dw-vault ;;
    docs/design/E0-13-facade-coverage.md) echo dw-app ;;
    docs/release/*.asc | docs/release/signing-identities.json) echo dw-app dw-update-manifest ;;
    rust/crates/dw-store-upgrade/data/* | rust/crates/dw-uri/testdata/app_connect/*) echo dw-engine ;;
    rust/crates/dw-uri/testdata/link-corpus/*) echo dw-fuzz ;;
    rust/crates/dw-update-manifest/testdata/* | rust/crates/dw-engine/tests/fixtures/mg07/*) echo dw-app ;;
    rust/crates/dw-engine/tests/fixtures/main-store-*) echo dw-store-upgrade ;;
  esac
}

# NUL-separated: git quotes unusual names otherwise. A failed diff fails this job.
git diff --no-renames --name-only -z HEAD^1 HEAD > "$changed"
docs_code='\.(rs|ts|tsx|js|mjs|json|toml|ya?ml|sh|py)$'
docs='^docs/|\.md$'
renderer_only='^apps/desktop/'
# CI files that no Rust job and no Rust test reads: every workflow but ci.yml, and the scripts of the kinds named here.
# Any other file under ci/ or .github/ runs the Rust tests.
ci_only='^\.github/workflows/|^\.github/CODEOWNERS$|^ci/release/|^ci/funds-paths\.txt$|^ci/github/(android|appimage|flatpak|funds-gate|ios|linux-(glibc|package|release)|macos|main-(result|suite)|nightly-(issue|result)|phone-candidate|release|settings|verify-minisign|workflow-lint)[^/]*$'
ci_rust='^\.github/workflows/ci\.yml$'
# Funds paths: send, signing, CoinJoin, keys, wallet storage, fees and coin selection,
# the engine and the Rust bindings.
funds_tree='^rust/|^apps/desktop/src/api/|\.rs$'
funds_word='send|sign|psbt|coin|fee|key|seed|phrase|mnemonic|vault|wallet|backup|restore|recover|lock|secur|biometr|transfer|withdraw|shield|mix|protx|masternode|collateral|governance|top-?up|fund|pay|utxo|balance|credit|regist|asset|spend|amount|address|invit|tx|pin'
# Renderer code can reach a funds flow from any file: only catalogs are exempt.
copy='^apps/desktop/src/i18n/catalog/[^/]+\.ts$'
# Stylesheets, fixture data, screens and desktop specs run the smoke set plus the changed specs. The shared harness
# and workflow files run the full UI suite. Other renderer changes run the smoke set.
# The fee bounds and the tests that meter Platform against them (#2687), and the masternode withdrawal's copy of
# Drive's destination rule (#2729).
fee_paths='^rust/crates/dw-engine/src/masternodes/withdrawal/(drive\.rs|tests\.rs|tests/drive_)|^rust/crates/dw-engine/src/platform/(credit_costs\.rs|credit_transfer\.rs|withdrawal\.rs|shielded_pool\.rs|fee_bound_tests\.rs|keys_policy\.rs|registration_platform\.rs|platform_fund)|^ci/github/fee-bounds\.sh$'
guard_paths='^apps/desktop/(scripts/(check-bundle|fixture-sentinels)\.mjs$|scripts/guard-negative-control\.sh$|vite\.config\.ts$|src/fixture/)'
lint=false rust=false renderer=false ui=false guard=false fees=false any=false full=false crates="" ui_mode=none ui_specs=0 ui_shards=1
add_crate() { [[ " $crates " == *" $1 "* ]] || crates="$crates $1"; }
set_ui_mode() {
  ui=true
  case $1 in
    full) ui_mode=full ;;
    targeted)
      if [[ $ui_mode == none || $ui_mode == smoke || $ui_mode == targeted ]]; then ui_mode=targeted; else ui_mode=full; fi ;;
    smoke)
      if [[ $ui_mode == none ]]; then ui_mode=smoke; elif [[ $ui_mode == targeted ]]; then ui_mode=targeted; fi ;;
  esac
}
ui_path_mode() {
  case $1 in
    apps/desktop/playwright.config.ts|apps/desktop/vite.config.ts|.github/workflows/ui.yml|.github/workflows/playwright.yml|ci/github/pr-jobs.sh|ci/github/playwright-files.sh|ci/github/playwright-seconds.txt)
      echo full ;;
    apps/desktop/src/styles/*|apps/desktop/src/fixture/*|apps/desktop/src/screens/*)
      echo targeted ;;
    apps/desktop/package.json|apps/desktop/pnpm-lock.yaml|apps/desktop/pnpm-workspace.yaml)
      if version_only "$1"; then return 1; else echo full; fi ;;
    apps/desktop/e2e/mobile/*.spec.ts|apps/desktop/e2e/*-snapshots/*) return 1 ;;
    apps/desktop/e2e/mobile/*) echo full ;;
    apps/desktop/e2e/*.spec.ts)
      if ! git cat-file -e "HEAD:$1" 2>/dev/null || [[ $1 == apps/desktop/e2e/visual.spec.ts || $1 == apps/desktop/e2e/layout-sweep.spec.ts ]]; then
        echo full
      else
        echo targeted
      fi ;;
    apps/desktop/e2e/*) echo full ;;
    apps/desktop/*) echo smoke ;;
    *) return 1 ;;
  esac
}
while IFS= read -r -d '' f; do
  any=true
  read_by=$(readers "$f")
  if [[ $f =~ $docs && $f != rust/* && ! $f =~ $docs_code && -z $read_by ]]; then kind=docs
  elif [[ $f =~ $renderer_only && -z $read_by ]]; then kind=renderer renderer=true
  elif [[ $f =~ $ci_only && ! $f =~ $ci_rust && -z $read_by ]]; then kind=ci lint=true renderer=true
  else kind=all rust=true renderer=true
    # Rust tests (Linux) tests only the workspace packages a pull request changes, and those that read a file it changes;
    # any other file that runs it (manifests, the lock, scripts, testdata) runs the whole workspace.
    if [[ $f =~ ^rust/(crates|bin)/([^/]+)/ && -f rust/${BASH_REMATCH[1]}/${BASH_REMATCH[2]}/Cargo.toml ]]; then
      add_crate "${BASH_REMATCH[2]}"
    elif [[ $f == rust/* || -z $read_by ]]; then full=true
    fi
    for crate in $read_by; do add_crate "$crate"; done
  fi
  if [[ $FUNDS_FULL_SUITE == true && $kind != docs && ! $f =~ $copy ]] \
    && [[ $f =~ $renderer_only || $f =~ $funds_tree || $(tr '[:upper:]' '[:lower:]' <<< "$f") =~ $funds_word ]]; then
    kind=funds rust=true renderer=true full=true
    set_ui_mode full
  fi
  if [[ $kind != docs ]] && mode=$(ui_path_mode "$f"); then
    set_ui_mode "$mode"
    [[ $mode == targeted && $f == apps/desktop/e2e/*.spec.ts ]] && ui_specs=$((ui_specs + 1))
  fi
  if [[ $f =~ $guard_paths ]]; then guard=true; fi
  if [[ $f =~ $fee_paths ]] || fee_lines "$f"; then fees=true; fi
  echo "$kind $f" >&2
done < "$changed"
if [[ $any == false ]]; then
  rust=true renderer=true guard=true
  set_ui_mode full
fi
if [[ $ui_mode == full ]]; then
  ui_shards=4
elif [[ $ui_mode == targeted && $ui_specs -ge 4 ]]; then
  ui_shards=2
fi
[[ $any == true && $full == false ]] || crates=""
[[ $rust == false ]] || lint=true
# A new Platform revision can change what Platform charges (#2687).
pin=$(git diff -U0 HEAD^1 HEAD -- rust/Cargo.toml rust/Cargo.lock)
if grep -qE '^[-+].*github\.com/[^/"]+/platform["?]' <<< "$pin"; then fees=true; fi
printf 'lint=%s\nrust=%s\nrenderer=%s\nui=%s\nui_mode=%s\nui_shards=%s\nguard=%s\ncrates=%s\nfees=%s\n' \
  "$lint" "$rust" "$renderer" "$ui" "$ui_mode" "$ui_shards" "$guard" "${crates# }" "$fees"
