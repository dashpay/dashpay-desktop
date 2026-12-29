#!/usr/bin/env bash
# Builds the iOS app from this checkout (docs/mobile.md).
#
#   scripts/ios-build.sh [debug|release] [sim|device]
#
# sim: an Apple-silicon simulator (aarch64-apple-ios-sim), unsigned; the
# default. device: an iPhone (aarch64-apple-ios), signed with the team in
# APPLE_DEVELOPMENT_TEAM. Needs macOS with Xcode, rustup, node and pnpm.
set -euo pipefail

profile=${1:-debug}
dest=${2:-sim}
case "$profile" in debug | release) ;; *) echo "usage: $0 [debug|release] [sim|device]" >&2; exit 2 ;; esac
case "$dest" in
  sim) target=aarch64-sim triple=aarch64-apple-ios-sim ;;
  device) target=aarch64 triple=aarch64-apple-ios ;;
  *) echo "usage: $0 [debug|release] [sim|device]" >&2; exit 2 ;;
esac

[ "$(uname -s)" = Darwin ] || { echo "iOS builds need macOS" >&2; exit 1; }
xcodebuild -version >/dev/null 2>&1 || { echo "iOS builds need Xcode (xcode-select -p)" >&2; exit 1; }
if [ "$dest" = device ] && [ -z "${APPLE_DEVELOPMENT_TEAM:-}" ]; then
  echo "a device build is signed: set APPLE_DEVELOPMENT_TEAM to your team id" >&2
  exit 1
fi

desktop=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$desktop/../.." && pwd)
apple="$repo/rust/crates/dw-app/gen/apple"

# rustup's cargo, not a Homebrew one, so rust/rust-toolchain.toml applies.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
(cd "$repo/rust" && rustup target add "$triple" >/dev/null)
node=$("$desktop/scripts/ios-tauri.sh" --which-node)
export PATH="$(dirname "$node"):$PATH"

cd "$desktop"
pnpm install --frozen-lockfile
args=(ios build --target "$target" --ci)
[ "$profile" = debug ] && args+=(--debug)
"$desktop/scripts/ios-tauri.sh" "${args[@]}"

find "$apple/build" \( -name '*.app' -o -name '*.ipa' \) -newer "$desktop/package.json" -prune -print
