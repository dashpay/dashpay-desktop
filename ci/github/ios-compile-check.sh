#!/usr/bin/env bash
# ci.yml (ios-check): does the phone app still compile for iOS, on a device and in the simulator? Nothing is linked and
# no IPA is packed; the release run and its daily run do that (ci/github/ios-release-build.sh).
#
#   ci/github/ios-compile-check.sh [TRIPLE...]
#
# `cargo check -p dw-app` for each target. The build scripts of Tauri and its plugins compile their Swift packages with
# `swift build` even for a check, the device plugin's (rust/crates/tauri-plugin-dw-device/ios) included, so Swift that
# does not compile fails here too.
#
# Needs macOS with Xcode, rustup with rust/rust-toolchain.toml's toolchain, and the pinned-sources protoc.
set -euo pipefail

triples=("$@")
((${#triples[@]})) || triples=(aarch64-apple-ios aarch64-apple-ios-sim)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
[[ "$(uname -s)" == Darwin ]] || { echo "ios-compile-check: needs macOS" >&2; exit 1; }
work=${RUNNER_TEMP:-$(mktemp -d)}/ios-check
rm -rf "$work"
mkdir -p "$work"

# shellcheck source=ci/github/ios-swift-seed.sh
source "$here/ios-swift-seed.sh"

cd "$root/rust"
rustup target add "${triples[@]}"
target_dir=$(cargo metadata --format-version 1 --no-deps --locked | jq -r .target_directory)
for triple in "${triples[@]}"; do
  SECONDS=0
  cargo check -p dw-app --lib --locked --target "$triple"
  compgen -G "$target_dir/$triple/debug/build/tauri-plugin-dw-device-*/out/swift-rs/tauri-plugin-dw-device" >/dev/null ||
    { echo "::error::ios-compile-check: the device plugin's Swift was not compiled for $triple" >&2; exit 1; }
  echo "ios-compile-check: Rust and Swift compile for $triple ($((SECONDS / 60)) min)"
done
