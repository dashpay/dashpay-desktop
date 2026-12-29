#!/usr/bin/env bash
# Select the Chromium Playwright files for a workflow shard. Full runs assign files, longest first, to the currently
# lightest shard, by the seconds in playwright-seconds.txt: a spec's size says little about its time. A spec that is
# not listed there counts by its size, at the listed ones' average. Smoke-plus-targeted runs stay small.
set -euo pipefail

mode=${1:?mode}
shard=${2:?shard}
shards=${3:?shards}
(( shard >= 1 && shard <= shards )) || { echo "invalid shard $shard/$shards" >&2; exit 2; }
repo=$(git -c safe.directory='*' rev-parse --show-toplevel 2>/dev/null) || repo=${GITHUB_WORKSPACE:-}
[[ -n $repo ]] || { echo "::error::cannot locate the Playwright repository" >&2; exit 2; }
cd "$repo/apps/desktop"

if [[ $mode == smoke ]]; then
  printf '%s\n' e2e/scenarios.spec.ts e2e/screens.spec.ts e2e/a11y.spec.ts
  exit 0
fi

if [[ $mode == targeted ]]; then
  changed_specs=$(git -c safe.directory="$repo" -C "$repo" diff --no-renames --name-only HEAD^1 HEAD -- 'apps/desktop/e2e/*.spec.ts') || {
    echo "::error::targeted Playwright spec listing failed" >&2
    exit 2
  }
  mapfile -t specs < <(sed -n 's#^apps/desktop/##p' <<< "$changed_specs" |
    grep -vE '^(e2e/mobile/|e2e/(scenarios|screens|a11y|layout-sweep)\.spec\.ts$)' || true)
  if (( shard == 1 )); then
    printf '%s\n' e2e/scenarios.spec.ts e2e/screens.spec.ts e2e/a11y.spec.ts
  fi
  if (( shards == 1 )); then
    printf '%s\n' "${specs[@]}"
  else
    for i in "${!specs[@]}"; do
      (( (i + 1) % shards + 1 == shard )) && printf '%s\n' "${specs[i]}"
    done
  fi
  exit 0
fi

[[ $mode == full ]] || { echo "unknown Playwright mode '$mode'" >&2; exit 2; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for ((i = 1; i <= shards; i++)); do : > "$tmp/$i"; done

declare -A seconds=()
listed="$repo/ci/github/playwright-seconds.txt"
if [[ -f $listed ]]; then
  while read -r took file || [[ -n ${took:-} ]]; do
    if [[ $took =~ ^[0-9]+$ && -n $file ]]; then seconds[$file]=$took; fi
  done < "$listed"
fi

declare -a weights
for ((i = 1; i <= shards; i++)); do weights[i]=0; done
sizes=$(
  find e2e -type f -name '*.spec.ts' \
    ! -path 'e2e/mobile/*' ! -name 'layout-sweep.spec.ts' -print0 |
    while IFS= read -r -d '' file; do
      wc -c < "$file" | awk -v f="$file" '{ print $1, f }' || exit 2
    done |
    sort -nr -k1,1 -k2,2
) || { echo "::error::Playwright file listing failed" >&2; exit 2; }
[[ -n $sizes ]] || { echo "::error::Playwright file listing is empty" >&2; exit 2; }
bytes=0 spent=0
while read -r size file; do
  if [[ -n ${seconds[$file]:-} ]]; then bytes=$((bytes + size)) spent=$((spent + seconds[$file])); fi
done <<< "$sizes"
((spent > 0 && bytes > 0)) || bytes=1 spent=1
# In milliseconds, so that a small unlisted spec still weighs something.
costs=$(while read -r size file; do
  if [[ -n ${seconds[$file]:-} ]]; then echo "$((seconds[$file] * 1000)) $file"; else echo "$((size * spent * 1000 / bytes)) $file"; fi
done <<< "$sizes" | sort -nr -k1,1 -k2,2)
while read -r cost file; do
  lightest=1
  for ((i = 2; i <= shards; i++)); do
    (( weights[i] < weights[lightest] )) && lightest=$i
  done
  printf '%s\n' "$file" >> "$tmp/$lightest"
  weights[lightest]=$((weights[lightest] + cost))
done <<< "$costs"
cat "$tmp/$shard"
