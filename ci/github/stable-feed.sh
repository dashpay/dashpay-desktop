#!/usr/bin/env bash
# Can an installed copy find a stable update right now? Prints "usable", or "none: <why>" when the app must say that no update
# information is published: no release is Latest, the Latest one has no signed manifest, or its manifest is not valid today. The
# installed-app tests accept that answer of the app only then. Fails when GitHub does not answer.
#
#   GH_TOKEN=... ci/github/stable-feed.sh owner/name
set -euo pipefail
repo=${1:?name the repository}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if ! gh api "repos/$repo/releases/latest" > "$work/latest.json" 2> "$work/err"; then
  grep -q 'HTTP 404' "$work/err" || { cat "$work/err" >&2; exit 1; }
  echo "none: no release is Latest"
  exit 0
fi
tag=$(jq -r .tag_name "$work/latest.json")
id=$(jq -r 'if ["stable-update.json", "stable-update.json.asc"] - [.assets[].name] == [] then .assets[] | select(.name == "stable-update.json") | .id else empty end' "$work/latest.json")
[[ -n "$id" ]] || { echo "none: $tag has no signed update manifest"; exit 0; }
gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$id" > "$work/manifest.json"
jq -r --arg tag "$tag" '(.released | fromdate) as $from | (.expires | fromdate) as $to |
  if now < $from or now >= $to then "none: the update manifest of \($tag) is valid from \(.released) to \(.expires)" else "usable" end' "$work/manifest.json"
