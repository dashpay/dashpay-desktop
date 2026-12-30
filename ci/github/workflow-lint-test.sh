#!/usr/bin/env bash
# Tests ci/github/workflow-lint.py on this repository and on small broken trees.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
lint=$here/workflow-lint.py
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

python3 -I "$lint" > /dev/null || { echo "FAIL: this repository's workflows"; fail=1; }

sha=3d3c42e5aac5ba805825da76410c181273ba90b1
# A tree with ci.yml and release.yml calling the composite action .github/actions/a.
tree() {
  rm -rf "$work/t"
  mkdir -p "$work/t/.github/workflows" "$work/t/.github/actions/a"
  printf '%s\n' "on: push" "jobs:" "  a:" "    steps:" "      - uses: actions/checkout@$sha # v7.0.1" \
    "      - uses: ./.github/actions/a" > "$work/t/.github/workflows/ci.yml"
  printf '%s\n' "on: push" "jobs:" "  b:" "    steps:" "      - uses: actions/checkout@$sha" \
    "      - uses: ./.github/actions/a" "        with:" "          cache: 'false'" > "$work/t/.github/workflows/release.yml"
  for wf in release-sign.yml release-sign-stable.yml release-publish-signed.yml ios-testflight.yml ios-testflight-again.yml ios-testflight-testers.yml; do
    printf '%s\n' "on: push" "jobs:" "  s:" "    steps:" "      - uses: actions/checkout@$sha" \
      > "$work/t/.github/workflows/$wf"
  done
  printf '%s\n' "inputs:" "  cache:" "    default: 'true'" "runs:" "  using: composite" "  steps:" \
    "    - if: inputs.cache == 'true'" "      uses: actions/cache/restore@$sha" \
    "      with:" "        path: \${{ runner.temp }}/pinned-sources" > "$work/t/.github/actions/a/action.yml"
}
expect() { # expect <pass|fail> <name> <file> <line...>: appends the lines to the file
  local want=$1 name=$2 file=$3
  shift 3
  tree
  printf '%s\n' "$@" >> "$work/t/$file"
  if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then got=pass; else got=fail; fi
  if [[ $got != "$want" ]]; then
    echo "FAIL: $name: expected $want, got $got"; cat "$work/err"; fail=1
  else
    echo "ok: $name"
  fi
}

ci=.github/workflows/ci.yml
rel=.github/workflows/release.yml
act=.github/actions/a/action.yml

expect pass "the base tree" "$ci"
expect pass "a pinned action with a path" "$ci" "      - uses: owner/repo/sub@$sha"
expect pass "a commented-out tag reference" "$ci" "      # - uses: owner/repo@v1"
expect fail "a tag" "$ci" "      - uses: owner/repo@v1"
expect fail "a branch" "$ci" "      - uses: owner/repo@main"
expect fail "a short SHA" "$ci" "      - uses: owner/repo@3d3c42e"
expect fail "a quoted tag" "$ci" "      - uses: 'owner/repo@v2'"
expect fail "a flow-style step at a tag" "$ci" "      - {name: x, uses: owner/repo@v2}"
expect fail "a block scalar at a tag" "$ci" "      - uses: >-" "          owner/repo@v2"
expect fail "an anchored tag" "$ci" "      - uses: &a owner/repo@v2" "      - uses: *a"
expect fail "no ref" "$ci" "      - uses: owner/repo"
expect fail "a tag in a composite action" "$act" "    - uses: owner/repo@v3"
expect fail "a reusable workflow at a tag" "$ci" "  c:" "    uses: owner/repo/.github/workflows/x.yml@v1"
expect fail "a docker image by tag" "$ci" "      - uses: docker://alpine:3.20"
expect pass "a docker image by digest" "$ci" "      - uses: docker://alpine@sha256:$(printf '%064d' 0)"
expect pass "a cache outside the release workflows" "$ci" "      - uses: actions/setup-node@$sha" \
  "        with: {cache: pnpm}" "      - uses: Swatinem/rust-cache@$sha"
expect fail "not YAML" "$ci" "  - : ["

for wf in release.yml release-sign.yml release-sign-stable.yml release-publish-signed.yml ios-testflight.yml ios-testflight-again.yml ios-testflight-testers.yml; do
  expect fail "$wf: rust-cache" ".github/workflows/$wf" "      - uses: Swatinem/rust-cache@$sha # v2.9.2"
  expect fail "$wf: setup-node cache" ".github/workflows/$wf" "      - uses: actions/setup-node@$sha" \
    "        with:" "          cache: pnpm"
done
expect fail "signing installs unpinned tools" .github/workflows/release-sign.yml \
  "      - run: brew install osslsigncode gnupg"
expect fail "publishing installs unpinned tools across lines" .github/workflows/release-publish-signed.yml \
  "      - run: |" "          brew install \\" "            osslsigncode"
expect fail "signing installs unpinned tools after an environment assignment" .github/workflows/release-sign.yml \
  "      - run: HOMEBREW_NO_AUTO_UPDATE=1 brew install gnupg"
expect fail "publishing installs unpinned tools after another command" .github/workflows/release-publish-signed.yml \
  "      - run: echo setup && brew install osslsigncode"
expect fail "signing upgrades an unpinned tool" .github/workflows/release-sign.yml \
  "      - run: brew upgrade osslsigncode"
expect pass "signing can read the Homebrew version" .github/workflows/release-sign.yml \
  "      - run: brew --version"
expect pass "signing uses the shared installer" .github/workflows/release-sign.yml \
  "      - run: bash ci/github/install-signing-tools.sh"
tree
mkdir -p "$work/t/ci/github"
printf '%s\n' 'brew install jq' > "$work/t/ci/github/install-signing-tools.sh"
printf '%s\n' '      - run: bash ci/github/install-signing-tools.sh' >> "$work/t/.github/workflows/release-sign.yml"
if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then
  echo "FAIL: signing helper installs unpinned tools: expected fail"; cat "$work/err"; fail=1
else
  echo "ok: signing helper installs unpinned tools"
fi
expect fail "setup-node cache in flow style" "$rel" "      - {uses: 'actions/setup-node@$sha', with: {cache: npm}}"
expect pass "setup-node without a cache" "$rel" "      - uses: actions/setup-node@$sha" "        with:" \
  "          node-version: 24"
expect fail "actions/cache of the Rust target" "$rel" "      - uses: actions/cache@$sha" "        with:" \
  "          path: rust/target" "          key: x"
expect fail "actions/cache with a verified and an unverified path" "$rel" "      - uses: actions/cache/restore@$sha" \
  "        with:" "          path: |" "            \${{ runner.temp }}/apt-cache" "            ~/.cargo" "          key: x"
expect fail "actions/cache of a checked download" "$rel" "      - uses: actions/cache/restore@$sha" \
  "        with:" "          path: \${{ runner.temp }}/cargo-cyclonedx" "          key: x"
expect fail "a lowercase rust-cache" "$rel" "      - uses: swatinem/rust-cache@$sha"
expect fail "a quoted uses key" "$rel" "      - \"uses\": Swatinem/rust-cache@$sha"
expect fail "a composite with caches called without cache: 'false'" "$rel" "      - uses: ./.github/actions/a"
expect fail "an unguarded cache step in a composite a release workflow calls" "$act" \
  "    - uses: actions/cache/save@$sha" "      with: {path: x, key: y}"
expect fail "an unpinned container image" "$rel" "    container: node:24"
expect fail "an unpinned service image" "$rel" "    services:" "      db: {image: 'postgres:17'}"
expect pass "a container image by digest" "$rel" "    container:" "      image: node@sha256:$(printf '%064d' 0)"
expect fail "rust-cache inside a local action a release workflow calls" "$act" \
  "    - uses: Swatinem/rust-cache@$sha"
expect fail "sccache's Actions cache" "$rel" "    env:" "      SCCACHE_GHA_ENABLED: 'true'"
expect fail "a compiler wrapper" "$rel" "    env: {RUSTC_WRAPPER: sccache}"
expect fail "a compiler wrapper set in a run script" "$rel" "      - run: echo RUSTC_WRAPPER=sccache >> \"\$GITHUB_ENV\""
expect fail "a caching action" "$rel" "      - uses: mozilla-actions/sccache-action@$sha"
expect fail "a cache input on another action" "$rel" "      - uses: pnpm/action-setup@$sha" "        with: {cache: true}"
expect fail "setup-python's cache" "$rel" "      - uses: actions/setup-python@$sha" "        with: {cache: pip}"
expect pass "a cache input set to false" "$rel" "      - uses: pnpm/action-setup@$sha" "        with: {cache: false}"
expect fail "a widened guard in a composite a release workflow calls" "$act" \
  "    - if: inputs.cache == 'true' || github.ref_type == 'tag'" "      uses: actions/cache/save@$sha" \
  "      with: {path: x, key: y}"
expect pass "the guard and more conditions" "$act" "    - if: inputs.cache == 'true' && steps.restore.outputs.cache-hit != 'true'" \
  "      uses: actions/cache/save@$sha" "      with: {path: x, key: y}"
expect fail "a negated guard" "$act" "    - if: \"!(inputs.cache == 'true')\"" \
  "      uses: actions/cache/save@$sha" "      with: {path: x, key: y}"
expect fail "the guard mixed with an embedded expression" "$act" \
  "    - if: inputs.cache == 'true' && \${{ true }}" "      uses: actions/cache/save@$sha" "      with: {path: x, key: y}"
expect pass "the guard in expression syntax" "$act" "    - if: \${{ inputs.cache == 'true' }}" \
  "      uses: actions/cache/save@$sha" "      with: {path: x, key: y}"
expect fail "a missing local workflow a release workflow calls" "$rel" "  c:" "    uses: ./.github/workflows/sub.yml"
tree
printf '%s\n' "  c:" "    uses: ./.github/workflows/sub.yml" >> "$work/t/$rel"
printf '%s\n' "on: workflow_call" "jobs:" "  d:" "    steps:" "      - uses: Swatinem/rust-cache@$sha" \
  > "$work/t/.github/workflows/sub.yml"
python3 -I "$lint" --root "$work/t" > "$work/err" 2>&1 || true
if grep -q 'sub.yml: jobs.d.steps\[0\]: restores a Rust cache' "$work/err"; then
  echo "ok: rust-cache in a reusable workflow a release workflow calls"
else
  echo "FAIL: rust-cache in a reusable workflow a release workflow calls"; fail=1
fi

expect fail "setup-go default cache" "$rel" "      - uses: actions/setup-go@$sha" "        with: {go-version: '1.24'}"
expect pass "setup-go with cache false" "$rel" "      - uses: actions/setup-go@$sha" "        with: {go-version: '1.24', cache: false}"
expect fail "setup-uv default enable-cache" "$rel" "      - uses: astral-sh/setup-uv@$sha" "        with: {version: '0.6'}"
expect pass "setup-uv with enable-cache false" "$rel" "      - uses: astral-sh/setup-uv@$sha" "        with: {version: '0.6', enable-cache: false}"
expect fail "setup-uv auto cache" "$rel" \
  "      - uses: astral-sh/setup-uv@$sha" "        with: {version: '0.6', enable-cache: auto}"
tree
printf '%s\n' 'on: release' 'jobs:' '  build:' '    steps:' \
  "      - uses: astral-sh/setup-uv@$sha" "        with: {enable-cache: auto}" > "$work/t/$rel"
if python3 -I "$lint" --root "$work/t" > "$work/err" 2>&1 || ! grep -q 'auto depends on' "$work/err"; then
  echo "FAIL: setup-uv auto needs a reason even on release events"; cat "$work/err"; fail=1
else
  echo "ok: setup-uv auto explains the release policy"
fi
expect fail "setup-node package-manager-cache" "$rel" "      - uses: actions/setup-node@$sha" "        with: {node-version: 24, package-manager-cache: true}"
expect fail "RUSTC_WORKSPACE_WRAPPER in env" "$rel" "    env: {RUSTC_WORKSPACE_WRAPPER: sccache}"
expect fail "ccache through CC in env" "$rel" "    env: {CC: 'ccache gcc'}"
expect fail "ccache through CXX in run" "$rel" "      - run: export CXX=\"ccache g++\""
expect fail "ccache after make flags" "$rel" "      - run: make -j4 CC=\"ccache gcc\""
expect fail "ccache after configure flags" "$rel" "      - run: ./configure --prefix=/x CC=\"ccache gcc\""
expect fail "ccache after quoted apostrophe" "$rel" "      - run: echo \"Dash's deps\"; export CC=\"ccache gcc\""
expect fail "quoted ccache env assignment" "$rel" "      - run: env \"CC=ccache gcc\" make"
expect fail "indented ccache assignment in a block" "$rel" \
  "      - run: |" "          if true; then" "            export CC=\"ccache gcc\"" "          fi"
expect fail "indented ccache assignment after a command" "$rel" \
  "      - run: |" "          echo setup" "            export CC=\"ccache gcc\""
expect fail "ccache in sh -c export" "$rel" \
  "      - run: sh -c \"export CC='ccache gcc'; make\""
expect fail "ccache in bash -c assignment" "$rel" \
  "      - run: bash -c \"cd x && CC=ccache make\""
expect fail "ccache by absolute path" "$rel" '      - run: export CC=/usr/bin/ccache'
expect fail "ccache compiler directory" "$rel" '      - run: CC=/usr/lib/ccache/gcc make'
expect fail "ccache compiler directory after CC" "$rel" '      - run: make CC=gcc CXX=/usr/lib/ccache/g++'
expect fail "exported ccache compiler directory" "$rel" '      - run: export CC=/usr/lib/ccache/gcc'
expect fail "quoted ccache path" "$rel" '      - run: export CC="/usr/bin/ccache gcc"'
expect fail "exported ccache lookup" "$rel" '      - run: export CC="$(command -v ccache) gcc"'
expect fail "ccache lookup after make" "$rel" '      - run: make CC="$(command -v ccache) gcc"'
expect fail "empty double quotes before ccache" "$rel" '      - run: export CC=""ccache'
expect fail "empty single quotes before ccache" "$rel" "      - run: export CC=''ccache"
expect fail "adjacent quotes around ccache" "$rel" '      - run: export CC="""ccache gcc"""'
expect fail "mixed quotes before ccache" "$rel" "      - run: make CC=\"\"'ccache gcc'"
expect fail "space inside the quote before ccache" "$rel" '      - run: export CC=" ccache gcc"'
expect fail "space inside adjacent quotes before ccache" "$rel" '      - run: export CXX=""" ccache g++"'
expect pass "ordinary compiler path" "$rel" '      - run: export CC=/usr/bin/gcc'
expect fail "appended ccache" "$rel" '      - run: CC+=ccache'
expect fail "backtick compiler lookup" "$rel" '      - run: CC="`command -v ccache` gcc"'
expect fail "ANSI-C quoted compiler" "$rel" "      - run: CC=\$'ccache'"
expect fail "escaped compiler name" "$rel" '      - run: CC=\ccache'
expect fail "compiler split across quotes" "$rel" '      - run: CC=c""cache'
expect fail "compiler fallback" "$rel" '      - run: CC="${X:-ccache} gcc"'
expect fail "space before compiler lookup" "$rel" '      - run: CC=" $(command -v ccache) gcc"'
expect fail "newline inside the compiler value" "$rel" '      - run: |' '          CC="' '          ccache gcc"'
expect fail "CMake C launcher" "$rel" '      - run: cmake -DCMAKE_C_COMPILER_LAUNCHER=ccache .'
expect fail "typed CMake CXX launcher" "$rel" '      - run: cmake -D CMAKE_CXX_COMPILER_LAUNCHER:FILEPATH=/usr/bin/ccache .'
expect fail "CMake launcher in env" "$rel" '    env: {CMAKE_CXX_COMPILER_LAUNCHER: ccache}'
expect pass "plain compiler fallback" "$rel" '      - run: CC="${X:-gcc}"'
expect pass "unrelated launcher" "$rel" '      - run: cmake -DCMAKE_C_COMPILER_LAUNCHER=distcc .'
expect pass "diagnostic text mentioning ccache" "$rel" \
  "      - run: echo \"CC=gcc compiles without ccache\""
expect pass "matrix axis named env" "$rel" \
  "    strategy:" "      matrix:" "        env: [staging, production]"
expect fail "env given as an expression" "$rel" "    env: \${{ fromJSON(vars.X) }}"
# The workflow-level env mapping must be checked too.
tree
printf '%s\n' 'env: {CC: "ccache gcc"}' >> "$work/t/$rel"
if python3 -I "$lint" --root "$work/t" >/dev/null 2>&1; then echo "FAIL: top-level env ccache: expected fail"; fail=1; else echo "ok: top-level env ccache"; fi
expect fail "actions/cache/restore with trailing slash" "$rel" "      - uses: actions/cache/restore/@$sha" "        with: {path: x, key: y}"

# Rule 5 (release.yml): only a job in an environment sees a secret, it builds nothing, and only publish writes.
sign=("  k:" "    environment: release-signing" "    steps:" "      - uses: actions/checkout@$sha")
expect pass "a keyed job that signs with a secret in its step env" "$rel" "${sign[@]}" \
  "      - uses: actions/download-artifact@$sha" "      - run: ci/github/android-sign.sh a b c" "        env:" \
  "          K: \${{ secrets.K }}" "      - uses: actions/upload-artifact@$sha"
expect fail "a secret in a build job" "$rel" "      - run: x" "        env:" "          K: \${{ secrets.K }}"
expect fail "all secrets as JSON in a build job" "$rel" "      - run: x" "        env:" "          K: \${{ toJSON(secrets) }}"
expect fail "a secret by index in a build job" "$rel" "      - run: x" "        env:" "          K: \${{ secrets['K'] }}"
expect fail "a secret in a keyed job's run text" "$rel" "${sign[@]}" "      - run: echo \${{ secrets.K }}"
expect fail "a secret in a keyed job's job-level env" "$rel" "${sign[@]}" "    env:" "      K: \${{ secrets.K }}"
expect fail "a keyed job that runs cargo" "$rel" "${sign[@]}" "      - run: cargo build --release"
expect fail "a keyed job that runs gradlew" "$rel" "${sign[@]}" "      - run: |" "          cd gen/android && ./gradlew assembleRelease"
expect fail "a keyed job that installs packages" "$rel" "${sign[@]}" "      - run: sudo apt-get install -y x"
expect fail "a keyed job that runs xcodebuild" "$rel" "${sign[@]}" "      - run: xcodebuild archive"
expect fail "a keyed job with another action" "$rel" "${sign[@]}" "      - uses: actions/setup-node@$sha"
expect fail "a reusable workflow handed every secret" "$rel" "  c:" "    uses: ./.github/workflows/release-sign.yml" "    secrets: inherit"
# A mapping whose value names no `secrets.` fails ONLY for the job-level `secrets:` rule, not the older secret-outside-env check.
tree
printf '%s\n' "  c:" "    uses: ./.github/workflows/release-sign.yml" "    secrets:" "      K: literal" >> "$work/t/$rel"
if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then
  echo "FAIL: a reusable workflow with a secrets mapping: expected fail"; fail=1
elif grep -q 'hands secrets to a reusable workflow' "$work/err" && ! grep -q 'names a secret outside' "$work/err"; then
  echo "ok: a reusable workflow with a secrets mapping"
else
  echo "FAIL: a reusable workflow with a secrets mapping: wrong error"; cat "$work/err"; fail=1
fi
expect fail "a build job that writes" "$rel" "    permissions:" "      contents: write"
expect pass "the publish job writes" "$rel" "  publish:" "    permissions:" "      contents: write" "    steps:" \
  "      - uses: actions/checkout@$sha"
expect fail "the workflow writes" "$rel" "permissions: write-all"
pre=("  preempt:" "    permissions:" "      actions: write" "      contents: read" "    steps:" "      - uses: actions/checkout@$sha")
expect pass "preempt cancels runs with actions: write" "$rel" "${pre[@]}" "      - run: ci/github/release-preempt.sh cancel"
expect fail "preempt writes contents too" "$rel" "  preempt:" "    permissions:" "      actions: write" "      contents: write"
expect fail "preempt with write-all" "$rel" "  preempt:" "    permissions: write-all"
expect fail "another job with actions: write" "$rel" "  other:" "    permissions:" "      actions: write"
expect fail "preempt runs cargo" "$rel" "${pre[@]}" "      - run: cargo build --release"
expect fail "preempt with another action" "$rel" "${pre[@]}" "      - uses: actions/setup-node@$sha"
expect fail "preempt in an environment" "$rel" "  preempt:" "    environment: release-signing" "    permissions:" "      actions: write"
expect fail "a secret in preempt" "$rel" "${pre[@]}" "      - run: x" "        env:" "          K: \${{ secrets.K }}"
again=("  again:" "    permissions:" "      actions: write" "      checks: read" "    steps:" "      - uses: actions/checkout@$sha")
from_main=("${again[@]}" "        with:" "          ref: main")
expect pass "again repeats a run with actions: write" "$rel" "${from_main[@]}" "      - run: ci/github/ios-testflight-again.sh check"
expect fail "again with the tag's script" "$rel" "${again[@]}"
expect fail "again with another branch's script" "$rel" "${again[@]}" "        with:" "          ref: \${{ github.ref }}"
expect fail "again writes contents too" "$rel" "  again:" "    permissions:" "      actions: write" "      contents: write"
expect fail "again runs cargo" "$rel" "${from_main[@]}" "      - run: cargo build --release"
expect fail "again with another action" "$rel" "${from_main[@]}" "      - uses: actions/setup-node@$sha"
expect fail "again in an environment" "$rel" "  again:" "    environment: release-signing" "    permissions:" "      actions: write"
expect fail "a secret in again" "$rel" "${from_main[@]}" "      - run: x" "        env:" "          K: \${{ secrets.K }}"

# release.yml publish gate: script-tests-macos must gate publish when defined.
macos_tests=("  script-tests-macos:" "    runs-on: macos-15" "    steps:" "      - uses: actions/checkout@$sha")
expect pass "publish gated on script-tests-macos" "$rel" "${macos_tests[@]}" \
  "  publish:" "    needs: [script-tests-macos]" \
  "    if: \${{ needs.script-tests-macos.result == 'success' }}" \
  "    permissions:" "      contents: write" "    steps:" "      - uses: actions/checkout@$sha"
expect fail "publish missing script-tests-macos in needs" "$rel" "${macos_tests[@]}" \
  "  publish:" "    needs: [b]" \
  "    if: \${{ needs.script-tests-macos.result == 'success' }}" \
  "    permissions:" "      contents: write" "    steps:" "      - uses: actions/checkout@$sha"
expect fail "publish missing script-tests-macos success check in if" "$rel" "${macos_tests[@]}" \
  "  publish:" "    needs: [script-tests-macos]" \
  "    if: \${{ !cancelled() }}" \
  "    permissions:" "      contents: write" "    steps:" "      - uses: actions/checkout@$sha"

# Rule 6: release and keyed jobs name a GitHub-hosted runner; other jobs reach the pool through a defaulted variable.
pool="\${{ vars.DASH_LIGHT_RUNNER || 'ubuntu-24.04' }}"
fork="github.event_name == 'pull_request' && github.event.pull_request.head.repo.full_name != github.repository"
forksafe="\${{ $fork && 'ubuntu-24.04' || vars.DASH_LIGHT_RUNNER || 'ubuntu-24.04' }}"
hosted='${{ fromJSON('"'"'{"linux":"ubuntu-24.04"}'"'"')[matrix.os] }}'
expect pass "the pool through a variable" "$ci" "    runs-on: $pool"
expect pass "a hosted runner from a matrix" "$ci" "    runs-on: $hosted"
expect fail "the pool by label" "$ci" "    runs-on: dash-x64-light"
expect fail "self-hosted labels as a list" "$ci" "    runs-on: [self-hosted, Linux]"
expect fail "the pool as the default" "$ci" "    runs-on: \${{ vars.X || 'dash-x64-build' }}"
expect fail "a variable without a default" "$ci" "    runs-on: \${{ vars.X }}"
expect fail "a default GitHub does not host" "$ci" "    runs-on: \${{ vars.X || 'ubuntu-core' }}"
expect fail "a default with an unknown version" "$ci" "    runs-on: \${{ vars.X || 'ubuntu-1' }}"
expect fail "another self-hosted label" "$ci" "    runs-on: ubuntu-core"
expect fail "a runner group" "$ci" "    runs-on: {group: dash-x64-build}"
expect fail "a matrix map with a pool label" "$ci" "    runs-on: \${{ fromJSON('{\"a\":\"ubuntu-24.04\",\"b\":\"dash-x64-build\"}')[matrix.os] }}"
expect pass "a hosted runner in the release workflow" "$rel" "    runs-on: macos-15"
expect fail "the pool in the release workflow" "$rel" "    runs-on: $pool"
expect fail "a self-hosted ubuntu- label in the release workflow" "$rel" "    runs-on: ubuntu-core"
choice() { echo "    runs-on: \${{ inputs.mac == 'intel' && '$1' || '$2' }}"; }
expect pass "a choice between two hosted Macs in a signing workflow" .github/workflows/ios-testflight.yml "$(choice macos-26-intel macos-26)"
expect fail "a choice with a self-hosted Mac" .github/workflows/ios-testflight.yml "$(choice macos-studio macos-26)"
expect fail "a choice that falls back to a self-hosted Mac" .github/workflows/ios-testflight.yml "$(choice macos-26-intel macos-studio)"
by_output() { echo "    runs-on: \${{ needs.decide.outputs.detached == 'true' && '$1' || '$2' }}"; }
decide=("    needs: decide" "  decide:" "    runs-on: ubuntu-24.04" "    outputs:" "      detached: x")
expect pass "another job's choice between two hosted Macs in the release workflow" "$rel" "$(by_output macos-15 macos-15-intel)" "${decide[@]}"
expect fail "another job's choice with a self-hosted Mac" "$rel" "$(by_output macos-studio macos-15-intel)" "${decide[@]}"
expect fail "another job's choice that falls back to a self-hosted Mac" "$rel" "$(by_output macos-15 macos-studio)" "${decide[@]}"
expect fail "a choice by a job that is not in needs" "$rel" "$(by_output macos-15 macos-15-intel)" "${decide[@]:1}"
expect fail "a choice by a job that does not exist" "$rel" "$(by_output macos-15 macos-15-intel)" "${decide[0]}"
expect fail "a choice by an output that does not exist" "$rel" "$(by_output macos-15 macos-15-intel)" "${decide[@]:0:4}" "      signed: x"
expect fail "another job's output as the runner" "$rel" "    runs-on: \${{ needs.decide.outputs.detached }}"
expect fail "an input as the runner" .github/workflows/ios-testflight.yml "    runs-on: \${{ inputs.mac }}"
expect pass "a choice between two hosted Macs in another workflow" "$ci" "$(choice macos-15-intel macos-latest)"
expect fail "a choice with a self-hosted Mac in another workflow" "$ci" "$(choice macos-studio macos-latest)"
expect fail "an always() job on a choice between two hosted Macs" "$ci" "$(choice macos-15-intel macos-latest)" "    if: always()"
expect fail "a self-hosted macos- label in a signing workflow" .github/workflows/release-sign.yml "    runs-on: macos-studio"
expect fail "a self-hosted windows- label in a job in an environment" "$ci" "    runs-on: windows-build" "    environment: settings-audit"
expect fail "a remote reusable workflow in a release workflow" "$rel" "  c:" "    uses: owner/repo/.github/workflows/x.yml@$sha"
expect fail "a remote reusable workflow" "$ci" "  c:" "    uses: owner/repo/.github/workflows/x.yml@$sha"
expect fail "the pool by label in a signing workflow" .github/workflows/release-sign-stable.yml "    runs-on: dash-x64-build"
expect fail "a job in an environment on the pool" "$ci" "    runs-on: $pool" "    environment: settings-audit"
expect fail "a job with a secret on the pool" "$ci" "    runs-on: $pool" "    env: {K: '\${{ secrets.K }}'}"
expect fail "an always() job on a hosted runner" "$ci" "    runs-on: ubuntu-24.04" "    if: always()"
expect fail "an always() job on a hosted matrix map" "$ci" "    runs-on: $hosted" "    if: always()"
expect pass "an always() job on the pool" "$ci" "    runs-on: $pool" "    if: \${{ always() && github.event_name == 'schedule' }}"
expect pass "a !cancelled() job on a hosted runner" "$ci" "    runs-on: ubuntu-24.04" "    if: \${{ !cancelled() }}"
expect fail "a job with a secret in capitals on the pool" "$ci" "    runs-on: $pool" "    env: {K: '\${{ SECRETS.K }}'}"
expect fail "a secret in capitals in a release build job" "$rel" "      - run: x" "        env:" "          K: \${{ SECRETS.K }}"
for perm in contents packages id-token attestations; do
  expect fail "a job with $perm: write on the pool" "$ci" "    runs-on: $pool" "    permissions: {$perm: write}"
done
expect fail "a job with write-all on the pool" "$ci" "    runs-on: $pool" "    permissions: write-all"
expect fail "a workflow with contents: write on the pool" "$ci" "    runs-on: $pool" "permissions: {contents: write}"
expect pass "a job that narrows the workflow's write permission" "$ci" "    runs-on: $pool" "    permissions: {contents: read}" \
  "permissions: {contents: write}"
expect pass "a job with issues: write on the pool" "$ci" "    runs-on: $pool" "    permissions: {issues: write}"
expect pass "a hosted job with contents: write" "$ci" "    runs-on: ubuntu-24.04" "    permissions: {contents: write}"
expect fail "a release write permission handed to a reusable workflow" "$ci" "  c:" "    uses: ./.github/workflows/ci.yml" \
  "    permissions: {contents: write}"
expect fail "ALWAYS() on a hosted runner" "$ci" "    runs-on: ubuntu-24.04" "    if: ALWAYS()"
expect fail "a cancelled() job on a hosted runner" "$ci" "    runs-on: ubuntu-24.04" "    if: cancelled()"
expect fail "a !success() job on a hosted runner" "$ci" "    runs-on: ubuntu-24.04" "    if: \${{ !success() }}"
on_pr() { # on_pr <pass|fail> <name> <runner>: ci.yml on pull requests
  tree
  printf '%s\n' "on:" "  pull_request:" "jobs:" "  a:" "    runs-on: $3" > "$work/t/$ci"
  if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then got=pass; else got=fail; fi
  if [[ $got == "$1" ]]; then echo "ok: $2"; else echo "FAIL: $2: expected $1, got $got"; cat "$work/err"; fail=1; fi
}
on_pr pass "a pull request job that keeps forks hosted" "$forksafe"
on_pr fail "a pull request job that sends forks to the pool" "$pool"
on_pr pass "a hosted pull request job" ubuntu-24.04
on_pr fail "a pull request job on a matrix label" "\${{ matrix.r }}"
on_pr fail "a pull request job on another job's output" "\${{ needs.x.outputs.r }}"
on_pr fail "a pull request job on an indexed variable" "\${{ vars['DASH_LIGHT_RUNNER'] || 'ubuntu-24.04' }}"
on_pr fail "a pull request job on VARS" "\${{ VARS.DASH_LIGHT_RUNNER || 'ubuntu-24.04' }}"
on_pr fail "a pull request job on another self-hosted label" gh-runner
on_pr fail "a fork check with a pool label" "\${{ $fork && 'dash-x64-light' || vars.DASH_LIGHT_RUNNER || 'ubuntu-24.04' }}"
# ci.yml's short jobs: the build pool through another job's output, which must be the checked expression.
build="\${{ fromJSON(needs.changes.outputs.short-runner || '\"ubuntu-24.04\"') }}"
same="github.event.pull_request.head.repo.full_name == github.repository"
output="\${{ steps.pool.outputs.short == 'true' && (github.event_name != 'pull_request' || $same && github.event.pull_request.user.type != 'Bot') && '{\"group\":\"dash-x64-build\",\"labels\":\"dash-x64-build\"}' || '\"ubuntu-24.04\"' }}"
on_build() { # on_build <pass|fail> <name> <runner> <output> [line of the job] [event]
  tree
  printf '%s\n' "on:" "  ${6:-pull_request}:" "jobs:" "  changes:" "    runs-on: ubuntu-24.04" "    outputs:" \
    "      short-runner: >-" "        $4" "  a:" "    runs-on: $3" "${5:-    needs: changes}" > "$work/t/$ci"
  if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then got=pass; else got=fail; fi
  if [[ $got == "$1" ]]; then echo "ok: $2"; else echo "FAIL: $2: expected $1, got $got"; cat "$work/err"; fail=1; fi
}
on_build pass "a job on the build pool" "$build" "$output"
on_build pass "a build pool job that main keeps hosted" \
  "\${{ fromJSON(github.ref != 'refs/heads/main' && needs.changes.outputs.short-runner || '\"ubuntu-24.04\"') }}" "$output"
on_build fail "a build pool job behind another condition" \
  "\${{ fromJSON(github.ref == 'refs/heads/main' && needs.changes.outputs.short-runner || '\"ubuntu-24.04\"') }}" "$output"
on_build fail "a build pool output without the fork check" "$build" "${output/$same && /}"
on_build fail "a build pool output without the bot check" "$build" "${output/ && github.event.pull_request.user.type \!= \'Bot\'/}"
on_build fail "a build pool output with another label" "$build" "${output//dash-x64-build/gh-runner}"
on_build fail "a build pool job without a hosted default" "\${{ fromJSON(needs.changes.outputs.short-runner) }}" "$output"
on_build fail "a build pool job with a secret" "$build" "$output" "    env: {K: '\${{ secrets.K }}'}"
on_build fail "an always() build pool job" "$build" "$output" "    if: always()"
on_build fail "a build pool job that names a job without the output" "${build/changes/other}" "$output"
on_build fail "a build pool job with another default" "${build/ubuntu-24.04/dash-x64-build}" "$output"
other="  other: {runs-on: ubuntu-24.04, outputs: {short-runner: '\"dash-x64-build\"'}}"
on_build fail "a build pool job that names a job with another output" "${build/changes/other}" "$output" "$other"
on_build pass "a build pool job beside one with another output" "$build" "$output" "$other"
for event in pull_request_target workflow_call workflow_run issue_comment; do
  on_build fail "a build pool job on $event" "$build" "$output" "    needs: changes" "$event"
done
on_pr fail "a build pool job without the changes output" "$build"
tree
printf '%s\n' "on: workflow_call" "jobs:" "  a:" "    runs-on: $pool" > "$work/t/.github/workflows/sub.yml"
if python3 -I "$lint" --root "$work/t" > /dev/null 2>&1; then
  echo "FAIL: a reusable workflow without the fork check: expected fail"; fail=1
else
  echo "ok: a reusable workflow without the fork check"
fi

# nightly.yml release-check: must run invite_create_gate --ignored when the test file exists.
tree
mkdir -p "$work/t/rust/bin/dwcli/tests"
: > "$work/t/rust/bin/dwcli/tests/invite_create_gate.rs"
printf '%s\n' "on: schedule" "jobs:" "  release-check:" "    steps:" \
  "      - uses: actions/checkout@$sha" \
  "      - run: cargo test -p dwcli --test invite_create_gate --locked -- --ignored" \
  > "$work/t/.github/workflows/nightly.yml"
if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then
  echo "ok: nightly release-check runs invite_create_gate"
else
  echo "FAIL: nightly release-check runs invite_create_gate: expected pass"; cat "$work/err"; fail=1
fi
printf '%s\n' "on: schedule" "jobs:" "  release-check:" "    steps:" \
  "      - uses: actions/checkout@$sha" \
  "      - run: cargo test --release -p dw-engine --features test-support --test mg04b_release_check --locked" \
  > "$work/t/.github/workflows/nightly.yml"
if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then
  echo "FAIL: nightly release-check omits invite_create_gate: expected fail"; fail=1
else
  echo "ok: nightly release-check omits invite_create_gate"
fi

# The workflows that run the released app reach no key, and nothing else uses their stand-in for github.com.
on_app() { # on_app <pass|fail> <name> <permissions> [job line...]
  local want=$1 name=$2 permissions=$3
  shift 3
  tree
  { printf '%s\n' "on: workflow_dispatch"; [[ -z "$permissions" ]] || echo "permissions: $permissions"
    printf '%s\n' "jobs:" "  a:" "    runs-on: ubuntu-24.04" "$@" "    steps:" "      - run: ci/update-test/start.sh"; } > "$work/t/.github/workflows/linux-smoke.yml"
  if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then got=pass; else got=fail; fi
  if [[ $got != "$want" ]] || { [[ $want == fail ]] && ! grep -q "downloaded app" "$work/err"; }; then
    echo "FAIL: $name: expected $want, got $got"; cat "$work/err"; fail=1
  else
    echo "ok: $name"
  fi
}
read='{contents: read, actions: read}'
on_app pass "an app test that only reads" "$read"
on_app pass "an app test whose job reads less" "$read" "    permissions: {contents: read, actions: none}"
on_app fail "an app test without stated permissions" ""
on_app fail "an app test with read-all" "read-all"
on_app fail "an app test with write-all" "write-all"
on_app fail "an app test that may write" "{contents: read, actions: write}"
on_app fail "an app test whose job may write" "$read" "    permissions: {id-token: write}"
on_app fail "an app test whose job has write-all" "$read" "    permissions: write-all"
on_app fail "an app test in an environment" "$read" "    environment: release-signing"
on_app fail "an app test in an environment with a URL" "$read" "    environment: {name: release-signing}"
on_app fail "an app test with a secret" "$read" "    env: {K: '\${{ secrets.K }}'}"
on_app fail "an app test with every secret" "$read" "    env: {K: '\${{ toJSON(secrets) }}'}"
on_app fail "an app test with a secret behind a condition" "$read" "    env: {K: '\${{ github.ref == 1 && secrets[github.ref] }}'}"
on_app pass "an app test whose job has another value of the run" "$read" "    env: {K: '\${{ github.ref }}'}"
on_app fail "an app test whose job hands out the token" "$read" "    env: {K: '\${{ github.token }}'}"
on_app fail "an app test whose job hands out the token by index" "$read" "    env: {K: '\${{ github[env.X] }}'}"
on_app fail "an app test whose job hands out the whole context" "$read" "    env: {K: '\${{ toJSON(github) }}'}"
on_app fail "an app test that hands every step the token" "$read
env: {K: '\${{ github.token }}'}"
expect fail "the stand-in in another workflow" "$ci" "      - run: bash ./ci/update-test/start.sh"
expect fail "the stand-in in a release workflow" "$rel" "      - run: ci/update-test/start.sh"
expect fail "the stand-in in an action" "$act" "    - run: ci/update-test/start.sh" "      shell: bash"

# Playwright container images must match @playwright/test, carry an @sha256 digest, and agree with e2e-docker.sh.
pw_digest="sha256:$(printf '%064d' 1)"
pw_other="sha256:$(printf '%064d' 2)"
pw_check() { # pw_check <pass|fail> <name> <wf1_image> <wf2_image> <script_digest>
  local want=$1 name=$2 img1=$3 img2=$4 sdig=$5
  tree
  mkdir -p "$work/t/apps/desktop/scripts"
  printf '{"devDependencies":{"@playwright/test":"1.65.2"}}\n' > "$work/t/apps/desktop/package.json"
  printf '%s\n' "playwright_digest=\"$sdig\"" 'image="mcr.microsoft.com/playwright:v${playwright}-noble@${playwright_digest}"' \
    > "$work/t/apps/desktop/scripts/e2e-docker.sh"
  printf '%s\n' "on: workflow_call" "jobs:" "  a:" "    runs-on: ubuntu-24.04" "    container:" "      image: $img1" \
    "    steps:" "      - uses: actions/checkout@$sha" > "$work/t/.github/workflows/playwright.yml"
  printf '%s\n' "on: workflow_call" "jobs:" "  a:" "    runs-on: ubuntu-24.04" "    container:" "      image: $img2" \
    "    steps:" "      - uses: actions/checkout@$sha" > "$work/t/.github/workflows/phone-ui.yml"
  if python3 -I "$lint" --root "$work/t" > /dev/null 2> "$work/err"; then got=pass; else got=fail; fi
  if [[ $got != "$want" ]]; then
    echo "FAIL: $name: expected $want, got $got"; cat "$work/err"; fail=1
  else
    echo "ok: $name"
  fi
}
pw_check pass "Playwright images pinned by version and matching digest" \
  "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "$pw_digest"
pw_check fail "Playwright image without digest" \
  "mcr.microsoft.com/playwright:v1.65.2-noble" "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "$pw_digest"
pw_check fail "Playwright image with wrong version tag" \
  "mcr.microsoft.com/playwright:v1.65.0-noble@$pw_digest" "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "$pw_digest"
pw_check fail "Playwright image digest mismatch across workflows" \
  "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_other" "$pw_digest"
pw_check fail "Playwright image digest mismatch with e2e-docker.sh" \
  "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "mcr.microsoft.com/playwright:v1.65.2-noble@$pw_digest" "$pw_other"

exit "$fail"
