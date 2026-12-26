#!/usr/bin/env bash
# Tests the Playwright file selector's smoke, targeted and full-suite invariants without a browser or network.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(git -C "$here/../.." rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cd "$repo/apps/desktop"
selector="$here/playwright-files.sh"
smoke=$("$selector" smoke 1 1)
[[ "$smoke" == $'e2e/scenarios.spec.ts\ne2e/screens.spec.ts\ne2e/a11y.spec.ts' ]] || {
  echo "FAIL: smoke set changed" >&2
  exit 1
}
echo "ok: smoke set"

find e2e -type f -name '*.spec.ts' ! -path 'e2e/mobile/*' ! -name 'layout-sweep.spec.ts' | sort > "$work/expected"
for shard in 1 2 3 4; do
  "$selector" full "$shard" 4 | sort > "$work/shard-$shard"
done
cat "$work"/shard-* | sort > "$work/all"
[[ -z $(sort "$work/all" | uniq -d) ]] || { echo "FAIL: full shards overlap" >&2; exit 1; }
diff -u "$work/expected" "$work/all"
echo "ok: full shards cover each desktop spec once"

mkdir -p "$work/seconds/apps/desktop/e2e" "$work/seconds/ci/github"
cp "$selector" "$work/seconds/ci/github/playwright-files.sh"
printf '# a comment\n90 e2e/slow.spec.ts\n40 e2e/big.spec.ts\n40 e2e/other.spec.ts\n500 e2e/removed.spec.ts\n' \
  > "$work/seconds/ci/github/playwright-seconds.txt"
printf 'x' > "$work/seconds/apps/desktop/e2e/slow.spec.ts"
for spec in big other; do head -c 1000 /dev/zero > "$work/seconds/apps/desktop/e2e/$spec.spec.ts"; done
head -c 100 /dev/zero > "$work/seconds/apps/desktop/e2e/unlisted.spec.ts"
git -C "$work/seconds" init -q
split=""
for shard in 1 2; do
  split+=$(cd "$work/seconds/apps/desktop" && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh full "$shard" 2 | tr '\n' ' ')"|"
done
[[ "$split" == "e2e/slow.spec.ts |e2e/other.spec.ts e2e/big.spec.ts e2e/unlisted.spec.ts |" ]] || {
  echo "FAIL: shards by seconds were '$split'" >&2
  exit 1
}
echo "ok: a full run shares out the listed seconds, and an unlisted spec by its size"

mkdir -p "$work/repo/apps/desktop/e2e/mobile" "$work/repo/ci/github"
cp "$selector" "$work/repo/ci/github/playwright-files.sh"
cd "$work/repo"
git init -q
git config user.name selector-test
git config user.email selector-test@example.invalid
printf 'base\n' > apps/desktop/e2e/home.spec.ts
printf 'base\n' > apps/desktop/e2e/other.spec.ts
printf 'base\n' > apps/desktop/e2e/scenarios.spec.ts
printf 'phone\n' > apps/desktop/e2e/mobile/phone.spec.ts
git add .
git commit -qm base
printf 'changed\n' > apps/desktop/e2e/home.spec.ts
printf 'new\n' > apps/desktop/e2e/new.spec.ts
printf 'changed\n' > apps/desktop/e2e/scenarios.spec.ts
printf 'changed\n' > apps/desktop/e2e/mobile/phone.spec.ts
git add .
git commit -qm change
targeted=$(cd apps/desktop && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh targeted 1 1)
[[ "$targeted" == $'e2e/scenarios.spec.ts\ne2e/screens.spec.ts\ne2e/a11y.spec.ts\ne2e/home.spec.ts\ne2e/new.spec.ts' ]] || {
  echo "FAIL: targeted set was '$targeted'" >&2
  exit 1
}
echo "ok: targeted specs plus smoke from apps/desktop"
workspace_targeted=$(cd "$work/repo/apps/desktop" && GITHUB_WORKSPACE="$repo" "$work/repo/ci/github/playwright-files.sh" targeted 1 1)
[[ "$workspace_targeted" == "$targeted" ]] || {
  echo "FAIL: explicit temporary GITHUB_WORKSPACE changed targeted selection" >&2
  exit 1
}
echo "ok: explicit temporary GITHUB_WORKSPACE stays isolated"
targeted_one=$(cd apps/desktop && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh targeted 1 2)
targeted_two=$(cd apps/desktop && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh targeted 2 2)
[[ "$targeted_one" == *e2e/scenarios.spec.ts* && "$targeted_one" == *e2e/new.spec.ts* && "$targeted_two" == *e2e/home.spec.ts* && "$targeted_two" != *e2e/scenarios.spec.ts* ]] || {
  echo "FAIL: two-shard targeted split did not keep smoke on shard 1 and a changed spec on shard 2" >&2
  exit 1
}
echo "ok: targeted two-shard split"

mkdir -p "$work/fail/apps/desktop/e2e" "$work/fail/ci/github"
cp "$selector" "$work/fail/ci/github/playwright-files.sh"
printf 'unreadable\n' > "$work/fail/apps/desktop/e2e/a-bad.spec.ts"
printf 'readable\n' > "$work/fail/apps/desktop/e2e/z-good.spec.ts"
chmod 000 "$work/fail/apps/desktop/e2e/a-bad.spec.ts"
cd "$work/fail"
git init -q
if (cd apps/desktop && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh full 1 1) > "$work/fail-output" 2> /dev/null; then
  echo "FAIL: unreadable Playwright spec did not fail selection" >&2
  exit 1
fi
echo "ok: unreadable spec fails full selection"

mkdir -p "$work/no-parent/apps/desktop/e2e" "$work/no-parent/ci/github"
cp "$selector" "$work/no-parent/ci/github/playwright-files.sh"
printf 'spec\n' > "$work/no-parent/apps/desktop/e2e/home.spec.ts"
cd "$work/no-parent"
git init -q
git config user.name selector-test
git config user.email selector-test@example.invalid
git add .
git commit -qm initial
if (cd apps/desktop && env -u GITHUB_WORKSPACE ../../ci/github/playwright-files.sh targeted 1 1) > "$work/no-parent-output" 2> /dev/null; then
  echo "FAIL: targeted selection did not fail without HEAD^1" >&2
  exit 1
fi
echo "ok: missing targeted diff parent fails selection"
