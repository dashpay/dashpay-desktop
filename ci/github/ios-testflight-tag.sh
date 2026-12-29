#!/usr/bin/env bash
# ios-testflight.yml (check): which commit a run builds, and whether it uploads. The workflow runs from main, so this
# check doesn't come from the tag it checks.
#
#   ios-testflight-tag.sh        from the env: EVENT, RUN_EVENT, TAG, RUN_SHA, DRY_RUN, and GitHub's own variables
#
# EVENT=workflow_run: a Release run started. It counts when a push started it (RUN_EVENT), its ref (TAG) is a release tag
# vX.Y.Z or vX.Y.Z-rc.N of this repository that points to the run's commit (RUN_SHA), and main contains that commit. Any
# other Release run ends here with go=false, without an error.
# EVENT=workflow_dispatch: a run by hand, on main. Without a TAG it is a dry run of main; the same check applies to a TAG.
# Writes go, upload, tag, sha, version, short and code to $GITHUB_OUTPUT. Needs gh (GH_TOKEN with contents: read).
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=repos/${GITHUB_REPOSITORY:?}
tag=${TAG:-}

out() { printf '%s\n' "$@" >> "$GITHUB_OUTPUT"; }
stop() {
  if [[ "$EVENT" == workflow_dispatch ]]; then
    echo "::error::$1" >&2
    exit 1
  fi
  echo "Nothing to do: $1"
  out go=false
  exit 0
}
# What GitHub answers, or nothing for a 404; any other error, three times in a row, ends the run.
ask() {
  local answer err try
  err=$(mktemp)
  for try in 1 2 3; do
    # On an error gh prints GitHub's answer to stdout, --jq or not.
    if answer=$(gh api "$1" --jq "$2" 2>"$err"); then
      echo "$answer"
      return
    fi
    if grep -q 'HTTP 404' "$err"; then return; fi
    cat "$err" >&2
    [[ $try == 3 ]] || sleep "${RETRY_SECONDS:-10}"
  done
  return 1
}

case ${EVENT:?} in
workflow_run)
  upload=true
  [[ "${RUN_EVENT:-}" == push ]] || stop "the Release run was not started by a push"
  ;;
workflow_dispatch)
  [[ "${DRY_RUN:-}" == false ]] && upload=true || upload=false
  [[ "${GITHUB_REF:-}" == refs/heads/main ]] || stop "start this workflow on main and name the tag in its input"
  if [[ -z "$tag" ]]; then
    [[ "$upload" == false ]] || stop "an upload needs a release tag"
    vars=$(mktemp)
    GITHUB_ENV=$vars "$here/release-version.sh"
    version=$(sed -n 's/^VERSION=//p' "$vars")
    sha=$GITHUB_SHA
  fi
  ;;
*) echo "::error::unexpected event $EVENT" >&2; exit 1 ;;
esac

if [[ -z "${version:-}" ]]; then
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || stop "the ref is not a release tag vX.Y.Z or vX.Y.Z-rc.N"
  object=$(ask "$repo/git/ref/tags/$tag" '"\(.object.type) \(.object.sha)"')
  # An annotated tag is an object of its own, which names the commit.
  while [[ "$object" == "tag "* ]]; do
    object=$(ask "$repo/git/tags/${object#tag }" '"\(.object.type) \(.object.sha)"')
  done
  [[ "$object" == "commit "* ]] || stop "there is no tag $tag"
  sha=${object#commit }
  [[ "$EVENT" == workflow_dispatch || "$sha" == "${RUN_SHA:-}" ]] || stop "the tag $tag points to another commit than the Release run's"
  status=$(ask "$repo/compare/refs/heads/main...$sha" .status)
  [[ "$status" == behind || "$status" == identical ]] || stop "the commit of $tag is not on main"
  version=${tag#v}
fi

short=$("$here/mobile-version.sh" short "$version")
code=$("$here/mobile-version.sh" code "$version")
echo "Build $version ($code) from $sha, upload: $upload"
out go=true "upload=$upload" "tag=$tag" "sha=$sha" "version=$version" "short=$short" "code=$code"
