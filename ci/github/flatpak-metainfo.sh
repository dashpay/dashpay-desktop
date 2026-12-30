#!/usr/bin/env bash
# ci/github/flatpak-bundle.sh and ci/github/tauri-build.sh: print the AppStream metainfo with the
# release being built as its only <release>. Flatpak (`flatpak info`) and Linux software centers
# take the app's version and release date from it.
#
#   ci/github/flatpak-metainfo.sh METAINFO VERSION DATE > OUT
#
# VERSION is the release version (ci/github/release-version.sh), DATE is YYYY-MM-DD. Everything
# between the <releases> and </releases> lines of METAINFO is replaced.
set -euo pipefail

src=${1:?usage: $0 METAINFO VERSION DATE}
version=${2:?}
date=${3:?}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.+~][0-9A-Za-z.+~-]+)?$ ]] || { echo "flatpak-metainfo: bad version $version" >&2; exit 1; }
[[ "$date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "flatpak-metainfo: bad date $date" >&2; exit 1; }

awk -v version="$version" -v date="$date" '
  /^ *<releases>$/ { print; printf "    <release version=\"%s\" date=\"%s\"/>\n", version, date; opened++; skip = 1; next }
  /^ *<\/releases>$/ { closed++; skip = 0 }
  !skip { print }
  END { if (opened != 1 || closed != 1 || skip) { print "flatpak-metainfo: expected one <releases> block in " FILENAME > "/dev/stderr"; exit 1 } }
' "$src"
