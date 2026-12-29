#!/usr/bin/env bash
# Tests ci/github/pr-jobs.sh on merge commits in a throwaway repository, and in ci.yml that a draft starts no job and that
# the last one wants every job a pull request needs. No network.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
export FUNDS_FULL_SUITE=false
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
git init -q "$work/repo"
cd "$work/repo"
moves=rust/crates/dw-engine/src/platform/platform_moves.rs
mkdir -p apps/desktop/{e2e/{mobile,visual.spec.ts-snapshots},src/{styles,screens,api/generated,fixture/vectors}} \
  rust/crates/{dw-engine/src/{platform,masternodes/withdrawal},dw-units/src,dw-uri/testdata/link-corpus,dw-engine/tests/fixtures/mg07} \
  docs/{contracts,release} ci/github .github/workflows
printf '{\n  "name": "app",\n  "version": "1.0.0",\n  "dependencies": {\n    "a": "1.0.0"\n  }\n}\n' > apps/desktop/package.json
printf '[package]\nversion = "1"\n[features]\n# fuzzing\nfee-meter = ["drive/full"]\n' > rust/crates/dw-engine/Cargo.toml
printf '[package]\n' > rust/crates/dw-units/Cargo.toml
printf 'platform = { git = "https://github.com/o/platform", rev = "1" }\nserde = "1"\n' > rust/Cargo.toml
printf 'fn a() {}\n/// What the fee source keeps: the band.\n    bound: (1, 2),\nfn fee_source() { fee_source_value }\nfn label() {}\n' > "$moves"
echo x | tee apps/desktop/src/styles/app.css apps/desktop/src/screens/Home.tsx apps/desktop/src/api/generated/commands.ts docs/ci.md \
  apps/desktop/README.md apps/desktop/vite.config.ts \
  apps/desktop/e2e/{home.spec.ts,axe.ts,spec-{1,2,3,4}.spec.ts,mobile/{home.spec,phone}.ts,visual.spec.ts-snapshots/home.png} apps/desktop/playwright.config.ts ci/github/playwright-seconds.txt \
  docs/contracts/a.md ci/a.sh ci/github/{release-a,rustc-one-large}.sh .github/workflows/{ci,nightly}.yml \
  apps/desktop/src/fixture/{handlers.ts,vectors/a.json} docs/release/{NOTES.md,release-key.asc} rust/crates/dw-units/{src/lib.rs,data.md} \
  rust/crates/{dw-uri/testdata/link-corpus,dw-engine/tests/fixtures/mg07}/a \
  rust/crates/dw-engine/src/platform/{credit_costs,credit_transfer,withdrawal,shielded_pool,dashpay}.rs \
  rust/crates/dw-engine/src/masternodes/withdrawal/drive.rs > /dev/null
git add apps rust docs ci .github
base=$(git commit-tree "$(git write-tree)" -m base)

# expect NAME "key=value ..." FILE SED: the outputs for a pull request that edits FILE with SED, or removes it (SED `-`).
expect() {
  local got want line
  git read-tree -u --reset "$base"
  if [[ $4 == - ]]; then
    git rm -q --cached "$3"
  else
    sed "$4" "$3" > "$work/new"
    cp "$work/new" "$3"
    git add -- "$3"
  fi
  git update-ref HEAD "$(git commit-tree "$(git write-tree)" -p "$base" -m merge)"
  if ! got=$("$here/pr-jobs.sh" 2> "$work/err"); then
    echo "FAIL: $1: $(tail -n 1 "$work/err")"
    fail=1
    return
  fi
  for want in $2; do
    line=$(grep "^${want%%=*}=" <<< "$got")
    line=${line// /_}
    [[ $line == "$want" ]] || { echo "FAIL: $1: expected $want, got $line"; fail=1; return; }
  done
  echo "ok: $1"
}
expect_pair() {
  local name=$1 want=$2 first=$3 first_sed=$4 second=$5 second_sed=$6 got line
  git read-tree -u --reset "$base"
  sed "$first_sed" "$first" > "$work/new"
  cp "$work/new" "$first"
  sed "$second_sed" "$second" > "$work/new"
  cp "$work/new" "$second"
  git add -- "$first" "$second"
  git update-ref HEAD "$(git commit-tree "$(git write-tree)" -p "$base" -m merge)"
  if ! got=$("$here/pr-jobs.sh" 2> "$work/err"); then
    echo "FAIL: $1: $(tail -n 1 "$work/err")"
    fail=1
    return
  fi
  for want_line in $want; do
    line=$(grep "^${want_line%%=*}=" <<< "$got")
    line=${line// /_}
    [[ $line == "$want_line" ]] || { echo "FAIL: $1: expected $want_line, got $line"; fail=1; return; }
  done
  echo "ok: $name"
}
expect_many_specs() {
  local got line
  git read-tree -u --reset "$base"
  for file in apps/desktop/e2e/spec-{1,2,3,4}.spec.ts; do
    echo y >> "$file"
    git add -- "$file"
  done
  git update-ref HEAD "$(git commit-tree "$(git write-tree)" -p "$base" -m merge)"
  if ! got=$("$here/pr-jobs.sh" 2> "$work/err"); then
    echo "FAIL: four changed specs: $(tail -n 1 "$work/err")"
    fail=1
    return
  fi
  for want in ui=true ui_mode=targeted ui_shards=2; do
    line=$(grep "^${want%%=*}=" <<< "$got")
    line=${line// /_}
    [[ $line == "$want" ]] || { echo "FAIL: four changed specs: expected $want, got $line"; fail=1; return; }
  done
  echo "ok: four changed specs use two targeted shards"
}

css=apps/desktop/src/styles/app.css pkg=apps/desktop/package.json engine=rust/crates/dw-engine
expect "a document runs nothing" "rust=false lint=false renderer=false ui=false fees=false" docs/ci.md 's/x/y/'
expect "a contract runs everything but the UI tests, for its reader" "rust=true lint=true renderer=true ui=false crates=dw-engine" docs/contracts/a.md 's/x/y/'
expect "a screen runs the targeted UI tests" "rust=false renderer=true ui=true ui_mode=targeted" apps/desktop/src/screens/Home.tsx 's/x/y/'
expect "a desktop README runs no UI tests" "rust=false renderer=false ui=false ui_mode=none" apps/desktop/README.md 's/x/y/'
expect "the Vite fixture configuration runs the full UI tests" "renderer=true ui=true ui_mode=full" apps/desktop/vite.config.ts 's/x/y/'
expect "a generated binding tests dw-app and the smoke UI tests" "rust=true renderer=true ui=true ui_mode=smoke crates=dw-app" apps/desktop/src/api/generated/commands.ts 's/x/y/'
expect "so do the fixture's handlers with targeted UI tests" "rust=true ui=true ui_mode=targeted crates=dw-app" apps/desktop/src/fixture/handlers.ts 's/x/y/'
expect "a vector tests both packages with targeted UI tests" "rust=true lint=true ui=true ui_mode=targeted" apps/desktop/src/fixture/vectors/a.json 's/x/y/'
expect "a pinned release key runs the Rust jobs" "rust=true lint=true" docs/release/release-key.asc 's/x/y/'
expect "the release notes do not" "rust=false lint=false" docs/release/NOTES.md 's/x/y/'
expect "a stylesheet runs the targeted UI tests" "rust=false renderer=true ui=true ui_mode=targeted" "$css" 's/x/y/'
expect "a removed stylesheet does too" "renderer=true ui=true ui_mode=targeted" "$css" -
expect "a version bump in package.json does not" "renderer=true ui=false ui_mode=none" "$pkg" 's/"version": "1.0.0"/"version": "1.0.1"/'
expect "a dependency in package.json does" "ui=true ui_mode=full" "$pkg" 's/"a": "1.0.0"/"a": "1.0.1"/'
expect "so does a version bump with a dependency" "ui=true" "$pkg" 's/1\.0\.0/1.0.1/'
expect "so does a nested version key" "ui=true" "$pkg" 's/    "a": "1.0.0"/    "version": "1.0.1"/'
e2e=apps/desktop/e2e
expect "a UI test runs targeted UI tests" "rust=false renderer=true ui=true ui_mode=targeted" $e2e/home.spec.ts 's/x/y/'
expect_many_specs
expect_pair "a renderer and spec run targeted UI tests" "ui=true ui_mode=targeted" apps/desktop/src/screens/Home.tsx 's/x/y/' $e2e/home.spec.ts 's/x/y/'
expect_pair "a spec and renderer run targeted UI tests" "ui=true ui_mode=targeted" $e2e/home.spec.ts 's/x/y/' apps/desktop/src/screens/Home.tsx 's/x/y/'
expect "a removed UI test runs the full suite" "ui=true ui_mode=full" $e2e/home.spec.ts -
expect "so does a helper of theirs with the full suite" "ui=true ui_mode=full" $e2e/axe.ts 's/x/y/'
expect "so does their configuration with the full suite" "ui=true ui_mode=full" apps/desktop/playwright.config.ts 's/x/y/'
expect "so do the seconds its shards are shared out by" "ui=true ui_mode=full" ci/github/playwright-seconds.txt 's/x/y/'
expect "a phone test does not: that suite skips it" "renderer=true ui=false ui_mode=none" $e2e/mobile/home.spec.ts 's/x/y/'
expect "a phone helper does: the suite imports some" "ui=true ui_mode=full" $e2e/mobile/phone.ts 's/x/y/'
expect "a screenshot does not: only the nightly compares" "renderer=true ui=false ui_mode=none" $e2e/visual.spec.ts-snapshots/home.png 's/x/y/'
expect "a crate tests that crate" "rust=true crates=dw-units fees=false" rust/crates/dw-units/src/lib.rs 's/x/y/'
expect "so does a document in it, which it may compile in" "rust=true lint=true crates=dw-units" rust/crates/dw-units/data.md 's/x/y/'
expect "a fixture tests its own package and the one that reads it" "rust=true crates=dw-engine_dw-app" $engine/tests/fixtures/mg07/a 's/x/y/'
expect "a file of a package without a manifest tests the whole workspace" "rust=true crates=" rust/crates/dw-uri/testdata/link-corpus/a 's/x/y/'
expect "a new script tests the whole workspace" "rust=true crates=" ci/a.sh 's/x/y/'
expect "so does one the Rust jobs run" "rust=true crates=" ci/github/rustc-one-large.sh 's/x/y/'
expect "so does ci.yml" "rust=true crates=" .github/workflows/ci.yml 's/x/y/'
expect "a release script runs lint, not the Rust tests" "rust=false lint=true renderer=true" ci/github/release-a.sh 's/x/y/'
expect "so does another workflow" "rust=false lint=true renderer=true" .github/workflows/nightly.yml 's/x/y/'
expect "a fee bound runs the fee tests" "crates=dw-engine fees=true" $engine/src/platform/credit_costs.rs 's/x/y/'
expect "the withdrawal's copy of Drive's rule does too" "crates=dw-engine fees=true" $engine/src/masternodes/withdrawal/drive.rs 's/x/y/'
for file in withdrawal credit_transfer shielded_pool; do
  expect "so does the reserve in $file.rs" "crates=dw-engine fees=true" "$engine/src/platform/$file.rs" 's/x/y/'
done
expect "another engine file does not" "crates=dw-engine fees=false" $engine/src/platform/dashpay.rs 's/x/y/'
expect "a bound in platform_moves.rs does" "fees=true" "$moves" 's/(1, 2)/(1, 3)/'
expect "a shield fee reserve in platform_moves.rs does" "fees=true" "$moves" 's/fee_source_value/shield_fee_reserve_credits/'
expect "its other code does not" "fees=false" "$moves" 's/fn label/fn name/'
expect "nor does a comment about a bound" "fees=false" "$moves" 's/the band/a band/'
expect "the fee-meter feature does" "fees=true" $engine/Cargo.toml 's/drive.full/drive/'
expect "the rest of that manifest does not" "fees=false" $engine/Cargo.toml 's/fuzzing/fuzz/'
expect "a new Platform revision does" "fees=true crates=" rust/Cargo.toml 's/rev = "1"/rev = "2"/'
expect "another dependency does not" "fees=false crates=" rust/Cargo.toml 's/serde = "1"/serde = "2"/'
FUNDS_FULL_SUITE=true expect "the funds switch runs everything on a funds path" "rust=true ui=true crates=" rust/crates/dw-units/src/lib.rs 's/x/y/'

# A draft starts none of the jobs that `changes` picks (docs/ci.md, "Drafts"): each one's `if` says so.
picked=$(awk '/^  [a-z][a-z0-9-]*:$/ { if (picked) print job, cond; job = $1; cond = "no if"; picked = 0 }
  /^    needs: \[?changes\]?$/ { picked = 1 } /^    if:/ { cond = $0; if (/>-$/) { getline; cond = $0 } }
  END { if (picked) print job, cond }' "${CI_YML:-$here/../../.github/workflows/ci.yml}")
[[ $(wc -l <<< "$picked") -ge 8 ]] || { echo "FAIL: found too few jobs that ci.yml picks"; fail=1; }
while IFS= read -r job; do
  if [[ $job == *"!github.event.pull_request.draft && "* || $job == *"!cancelled() && github.event_name != 'pull_request' && "* ]]; then
    echo "ok: no ${job%%:*} on a draft"
  else echo "FAIL: ${job%%:*} runs on a draft"; fail=1; fi
done <<< "$picked"

# The step of ci.yml's required "Rust tests (Linux)" that stands for every job. GitHub counts a skipped one as passed.
awk '/^      - name: Require every job this run needs$/ { step = 1 } step && /^        run: \|$/ { run = 1; next }
  run && /^ {0,9}[^ ]/ { exit } run' "$here/../../.github/workflows/ci.yml" | sed 's/^ \{10\}//' > "$work/gate.sh"
grep -q expect "$work/gate.sh" || { echo "FAIL: no such step in ci.yml"; fail=1; }
gate() { # gate <name> <pass|fail> <VAR=value...>: over a green run of a pull request that needs all but the fee bounds
  local got=pass name=$1 want=$2
  shift 2
  env GITHUB_EVENT_NAME=pull_request DRAFT=false CHANGES=success RUST_NEEDED=true BUILD=success LIBRARY=success INTEGRATION=success \
    FEES=skipped FEES_NEEDED=false LINT=success LINT_NEEDED=true RENDERER=success RENDERER_NEEDED=true "$@" \
    bash -eo pipefail "$work/gate.sh" > /dev/null || got=fail
  if [[ $got == "$want" ]]; then echo "ok: $name"; else echo "FAIL: $name: expected $want, got $got"; fail=1; fi
}
no_rust=(RUST_NEEDED=false BUILD=skipped LIBRARY=skipped INTEGRATION=skipped)
gate "every job passed" pass
gate "a renderer change needs no Rust job" pass "${no_rust[@]}" LINT=skipped LINT_NEEDED=false
gate "a document needs no job" pass "${no_rust[@]}" LINT=skipped LINT_NEEDED=false RENDERER=skipped RENDERER_NEEDED=false
for job in CHANGES BUILD LIBRARY INTEGRATION LINT RENDERER; do
  for result in failure cancelled skipped; do gate "$job needed, $result" fail "$job=$result"; done
done
gate "the fee bounds needed and passed" pass FEES=success FEES_NEEDED=true
gate "the fee bounds needed, skipped" fail FEES_NEEDED=true
unknown=(RUST_NEEDED= FEES_NEEDED= LINT_NEEDED= RENDERER_NEEDED=)
gate "without an answer it fails, though every job passed" fail CHANGES=failure "${unknown[@]}"
gate "without an answer on main every job had to run" fail GITHUB_EVENT_NAME=push DRAFT= CHANGES=failure "${unknown[@]}" LIBRARY=skipped
gate "main reports a red lint once" pass GITHUB_EVENT_NAME=push DRAFT= LINT=failure
gate "a draft's own job passes, under another name" pass DRAFT=true "${no_rust[@]}"

# Every file outside its package that Rust code names runs the tests of the package that names it. Left out: testdata/
# but for its documents, which runs the whole workspace, and the scans that the Rust jobs run whichever packages changed
# (rust-tests.sh).
repo=$(git -C "$here" rev-parse --show-toplevel)
packages=$(git -C "$repo" ls-files -- 'rust/crates/*/Cargo.toml' 'rust/bin/*/Cargo.toml')
names=$(cut -d/ -f3 <<< "$packages" | paste -sd'|')
bins=$(sed -n 's#^rust/bin/\([^/]*\)/.*#\1#p' <<< "$packages" | paste -sd'|')
named=$(git -C "$repo" grep -oE \
  -e '"(\{[^}]*\})?/?(\.\./)*(apps/desktop|docs|ci|packaging|\.github|scripts|tools|probes|rust/(crates|bin)/[^/" ]+)/[^" ]+' \
  -e '"(\{[^}]*\})?/?((\.\./)+testdata/[^" ]+|(\.\./){3,}[^/" ]+)\.md' \
  -e '"(\{[^}]*\})?/?(\.\./)+((crates|bin)/)?('"$names"')/[^" ]+' -- 'rust/**/*.rs' \
  ':!rust/crates/dw-protx/tests/no_operator_signing.rs' ':!rust/crates/dw-engine/tests/shielded_keyset_in_process.rs' \
  ':!rust/crates/dw-engine/tests/engine_only_vault_calls.rs' |
  sed -E 's#^rust/fuzz/#rust/crates/dw-fuzz/#; s#^rust/(crates|bin)/([^/]+)/[^:]*:"(\{[^}]*\})?/?(\.\./)*#\2 #
    s# ((crates|bin)/)?('"$names"')/# rust/crates/\3/#; s# rust/crates/('"$bins"')/# rust/bin/\1/#' | sort -u)
checked=0 empty=$(git commit-tree "$(git mktree < /dev/null)" -m empty) blob=$(echo x | git hash-object -w --stdin)
# The packages as they are: pr-jobs.sh runs the whole workspace for a file of a package without a manifest.
while IFS= read -r file; do
  mkdir -p "${file%/*}"
  echo x > "$file"
done <<< "$packages"
while read -r crate path; do
  # A directory outside rust/ stands for its code, data and keys: not its documents, pictures or certificates.
  while IFS= read -r file; do
    git read-tree --empty
    git update-index --add --cacheinfo "100644,$blob,$file"
    git update-ref HEAD "$(git commit-tree "$(git write-tree)" -p "$empty" -m merge)"
    got=$("$here/pr-jobs.sh" 2> /dev/null)
    crates=$(sed -n 's/^crates=//p' <<< "$got")
    checked=$((checked + 1))
    if ! grep -qx 'rust=true' <<< "$got" || [[ -n $crates && " $crates " != *" $crate "* ]]; then
      echo "FAIL: $crate reads $file, which does not run its tests: add it to readers() in ci/github/pr-jobs.sh"
      fail=1
    fi
  done < <(git -C "$repo" ls-files -- "$path" | if [[ -d $repo/$path && $path != rust/* ]]; then grep -E '\.(rs|tsx?|js|mjs|json|toml|ya?ml|sh|py|asc)$'; else cat; fi)
done <<< "$named"
[[ $checked -ge 10 ]] || { echo "FAIL: found only $checked files outside their package that Rust code reads"; fail=1; }
echo "ok: the packages that read $checked files outside their own directory"

# A scan is run by its name: one that was renamed would run in no pull request that leaves its package alone.
scans=$(sed -n "s/^scans='\(.*\)'$/\1/p" "$here/rust-tests.sh" | grep -oE 'binary\(=[a-z0-9_]+' | cut -d= -f2)
[[ $(wc -l <<< "$scans") -ge 4 ]] || { echo "FAIL: found no scans in rust-tests.sh"; fail=1; }
for scan in $scans; do
  compgen -G "$repo/rust/crates/*/tests/$scan.rs" > /dev/null || { echo "FAIL: no test file $scan.rs, which rust-tests.sh runs"; fail=1; }
done
scans=$(sed -n "s/^library_scans='package(=dw-app) & test(\/::(\([a-z0-9_|]*\))\$\/)'$/\1/p" "$here/rust-tests.sh" | tr '|' '\n')
[[ $(wc -w <<< "$scans") -ge 2 ]] || { echo "FAIL: found no library scans in rust-tests.sh"; fail=1; }
for scan in $scans; do
  git -C "$repo" grep -qF "fn $scan()" -- rust/crates/dw-app/src || { echo "FAIL: dw-app has no test '$scan', which rust-tests.sh runs"; fail=1; }
done
echo "ok: the scans that rust-tests.sh names"
exit "$fail"
