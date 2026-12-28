#!/usr/bin/env bash
# fetched.sh LOG owner/name vX.Y.Z FILE: did the app itself take the update manifest, its signature and FILE from the stand-in? If
# not, the update came from somewhere else, and the run says nothing about these files.
set -euo pipefail
log=$1 repo=$2 tag=$3 file=$4
for path in latest/download/stable-update.json latest/download/stable-update.json.asc "download/$tag/$file"; do
  awk '$3 ~ /^dashpay-desktop\// { $1 = $2 = $3 = ""; print }' "$log" | grep -F "\"GET /$repo/releases/$path HTTP/1.1\" 200" > /dev/null ||
    { echo "::error::update-test: the app did not take $path from the stand-in" >&2; cat "$log" >&2; exit 1; }
done
echo "the app took the update manifest, its signature and $file from the stand-in"
