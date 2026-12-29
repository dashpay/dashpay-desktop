#!/usr/bin/env bash
# ci.yml (changes), on a pull request: do the changed files need android-check, ios-check and phone-ui? Prints android=,
# ios= and suite= (docs/ci.md, "The phone app"). Compares HEAD, the merge commit, with its first parent.
set -euo pipefail

# What the phone builds compile. Tests, the CLI and the fuzz targets are not in the phone app.
phone='^rust/|^ci/android/|^ci/github/(android-(sdk|gradle-setup|compile-check)|phone-changes|pool-runner|rust-toolchain-only|install-protoc|tenderdash-sources)\.sh$|^\.github/actions/(pinned-sources|pool-runner)/|^apps/desktop/scripts/android-check\.sh$|^\.github/workflows/ci\.yml$'
not_phone='^rust/(bin|fuzz)/|/tests/|_tests\.rs$|\.md$'
apple='\.swift$|^rust/Cargo\.lock$|^rust/crates/dw-app/gen/apple/|^rust/crates/tauri-plugin-dw-device/ios/|^ci/github/ios-(compile-check\.sh|swift-)'
# What runs the phone suite, which no other pull request job would try. Its specs and the renderer wait for main.
suite_itself='^\.github/workflows/phone-ui\.yml$|^apps/desktop/(scripts/phone-suite\.sh|playwright\.mobile\.config\.ts)$'
ios_only='target_os *= *"ios"|target_vendor *= *"apple"'

list=$(mktemp)
trap 'rm -f "$list"' EXIT
# NUL-separated: git quotes unusual names otherwise.
git diff --no-renames --name-only -z HEAD^1 HEAD > "$list"
android=false ios=false suite=false any=false
while IFS= read -r -d '' f; do
  any=true
  if [[ $f =~ $phone && ! $f =~ $not_phone ]]; then
    android=true
    # As it is and as it was: iOS code taken out may still be called.
    if [[ $f =~ \.rs$|/Cargo\.toml$ ]] && grep -qE "$ios_only" <<< "$(git show "HEAD:$f" 2>/dev/null || true; git show "HEAD^1:$f" 2>/dev/null || true)"; then ios=true; fi
  fi
  if [[ $f =~ $apple ]]; then ios=true; fi
  if [[ $f =~ $suite_itself ]]; then suite=true; fi
done < "$list"
[[ $any == true ]] || android=true ios=true suite=true
printf 'android=%s\nios=%s\nsuite=%s\n' "$android" "$ios" "$suite"
