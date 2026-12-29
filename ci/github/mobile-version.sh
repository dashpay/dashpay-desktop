#!/usr/bin/env bash
# release.yml (android, ios): the numeric version a phone build carries, from the release version.
#
#   ci/github/mobile-version.sh code VERSION    Android versionCode and iOS CFBundleVersion
#   ci/github/mobile-version.sh short VERSION   iOS CFBundleShortVersionString (X.Y.Z)
#
# code = X * 10^7 + Y * 10^5 + Z * 10^3 + S, where S is N for a candidate X.Y.Z-rc.N, 999 for the release X.Y.Z,
# and 0 for anything else (dev builds, dry runs); never below 1. So X.Y.Z-rc.N+1 installs over X.Y.Z-rc.N, X.Y.Z
# over all its candidates, and every build of a later X.Y.Z over every build of an earlier one: Android refuses to
# install a lower versionCode over a higher one. Y and Z stay below 100, N below 999 and the code at most
# 2,100,000,000 (Google Play's limit), or the script fails.
set -euo pipefail

mode=${1:?usage: $0 code|short VERSION}
version=${2:?usage: $0 code|short VERSION}
[[ "$version" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)(-([0-9A-Za-z.-]+))?(\+[0-9A-Za-z.-]+)?$ ]] ||
  { echo "mobile-version: $version is not a semantic version" >&2; exit 1; }
major=$((10#${BASH_REMATCH[1]}))
minor=$((10#${BASH_REMATCH[2]}))
patch=$((10#${BASH_REMATCH[3]}))
pre=${BASH_REMATCH[5]}

case "$mode" in
short) echo "$major.$minor.$patch" ;;
code)
  ((minor < 100 && patch < 100)) || { echo "mobile-version: $version: minor and patch must be below 100" >&2; exit 1; }
  if [[ -z "$pre" ]]; then
    s=999
  elif [[ "$pre" =~ ^rc\.([0-9]+)$ ]]; then
    s=$((10#${BASH_REMATCH[1]}))
    ((s >= 1 && s < 999)) || { echo "mobile-version: $version: a candidate number must be 1 to 998" >&2; exit 1; }
  else
    s=0
  fi
  code=$((major * 10000000 + minor * 100000 + patch * 1000 + s))
  ((code >= 1)) || code=1
  ((code <= 2100000000)) || { echo "mobile-version: $version: code $code is above 2100000000" >&2; exit 1; }
  echo "$code"
  ;;
*) echo "usage: $0 code|short VERSION" >&2; exit 2 ;;
esac
