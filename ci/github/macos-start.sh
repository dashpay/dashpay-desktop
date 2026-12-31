#!/usr/bin/env bash
# macos-start.yml (check): is TAG a release candidate whose macOS disk image is published? Writes go=true or go=false to
# $GITHUB_OUTPUT. A stable version is left alone: its gate has app tests of its own (ci/release/promotion-gate.sh).
# Needs gh (GH_TOKEN with contents: read) and GITHUB_REPOSITORY.
set -euo pipefail
tag=${TAG:?} go=false
if [[ "$tag" != *-rc.* ]]; then
  echo "$tag is no release candidate"
else
  err=$(mktemp)
  for try in 1 2 3; do
    # On an error gh prints GitHub's answer to stdout, --jq or not.
    if answer=$(gh api "repos/${GITHUB_REPOSITORY:?}/releases/tags/$tag" \
      --jq 'any(.assets[]; .state == "uploaded" and (.name | endswith("-macos-universal.dmg")))' 2>"$err"); then
      go=$answer
      break
    fi
    if grep -q 'HTTP 404' "$err"; then break; fi
    cat "$err" >&2
    [[ $try != 3 ]] || { echo "::error::GitHub doesn't say whether $tag is published" >&2; exit 1; }
    sleep "${RETRY_SECONDS:-10}"
  done
  echo "$tag has a published disk image: $go"
fi
if [[ $go == false && ${GITHUB_EVENT_NAME:-} == workflow_dispatch ]]; then
  echo "::error::there is no published disk image of a release candidate $tag" >&2
  exit 1
fi
echo "go=$go" >> "$GITHUB_OUTPUT"
