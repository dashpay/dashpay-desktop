#!/usr/bin/env bash
# ios-testflight.yml (sign): signs the app of an unsigned .xcarchive for the App Store, in place.
#
#   ci/github/ios-sign-archive.sh ARCHIVE PROFILE IDENTITY
#
# IDENTITY is the certificate's SHA-1 in the keychain. The entitlements are the committed file's plus the ones Xcode adds
# from the App Store profile; without application-identifier the app could not reach its Keychain items.
set -euo pipefail

archive=${1:?usage: $0 ARCHIVE PROFILE IDENTITY}
profile=${2:?usage: $0 ARCHIVE PROFILE IDENTITY}
identity=${3:?usage: $0 ARCHIVE PROFILE IDENTITY}

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
app=$archive/Products/Applications/DashPay.app
[[ -d "$app" ]] || { echo "::error::ios-sign-archive: no $app" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

security cms -D -i "$profile" -o "$work/profile.plist"
from_profile() { /usr/libexec/PlistBuddy -c "Print :Entitlements:$1" "$work/profile.plist" 2>/dev/null; }
entitlements=$work/app.entitlements
cp "$root/rust/crates/dw-app/gen/apple/dw-app_iOS/dw-app_iOS.entitlements" "$entitlements"
if grep -qF '$(' "$entitlements"; then
  echo "::error::ios-sign-archive: the entitlements file has a build setting this script does not expand" >&2
  exit 1
fi
app_id=$(from_profile application-identifier)
team=$(from_profile com.apple.developer.team-identifier)
add() { /usr/libexec/PlistBuddy -c "Add :$1 $2 $3" "$entitlements"; }
add application-identifier string "$app_id"
add com.apple.developer.team-identifier string "$team"
add get-task-allow bool false
[[ "$(from_profile beta-reports-active || true)" != true ]] || add beta-reports-active bool true

cp "$profile" "$app/embedded.mobileprovision"
if [[ -d "$app/Frameworks" ]]; then
  find "$app/Frameworks" -depth \( -name '*.framework' -o -name '*.dylib' \) -print0 |
    xargs -0 -n 1 codesign --force --sign "$identity" --timestamp=none
fi
codesign --force --sign "$identity" --timestamp=none --generate-entitlement-der --entitlements "$entitlements" "$app"
codesign --verify --deep --strict "$app"

plutil -replace ApplicationProperties.SigningIdentity -string 'Apple Distribution' "$archive/Info.plist"
plutil -replace ApplicationProperties.Team -string "$team" "$archive/Info.plist"
echo "ios-sign-archive: signed $app_id" >&2
