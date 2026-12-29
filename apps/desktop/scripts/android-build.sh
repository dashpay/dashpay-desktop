#!/usr/bin/env bash
# Builds the Android app from this checkout (docs/mobile.md).
#
#   scripts/android-build.sh [debug|release] [abi...]
#
# abi: x86_64 (the emulator; the debug default), aarch64 (phones; the
# release default), armv7, i686. Needs ANDROID_HOME (SDK with platform 36
# and an NDK), JDK 17, node and pnpm. A release APK is unsigned.
set -euo pipefail

profile=${1:-debug}
shift || true
case "$profile" in
  debug) default_abi=x86_64 ;;
  release) default_abi=aarch64 ;;
  *) echo "usage: $0 [debug|release] [x86_64|aarch64|armv7|i686]..." >&2; exit 2 ;;
esac
abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=("$default_abi")

desktop=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$desktop/../.." && pwd)

: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
if [ -z "${NDK_HOME:-}" ]; then
  NDK_HOME=$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1 || true)
fi
[ -n "$NDK_HOME" ] && [ -d "$NDK_HOME" ] || { echo "no NDK under $ANDROID_HOME/ndk; set NDK_HOME" >&2; exit 1; }
export ANDROID_HOME NDK_HOME ANDROID_NDK_HOME="$NDK_HOME"
# rs-x11-hash builds with a bare `clang`, not the NDK's: without the NDK
# sysroot it reads the host's libc headers (and fails on aarch64).
sysroot=$(find "$NDK_HOME/toolchains/llvm/prebuilt" -mindepth 2 -maxdepth 2 -name sysroot -type d 2>/dev/null | head -n 1 || true)
[ -n "$sysroot" ] && [ -d "$sysroot" ] || { echo "no sysroot in $NDK_HOME" >&2; exit 1; }

targets=()
for abi in "${abis[@]}"; do
  case "$abi" in
    x86_64) triple=x86_64-linux-android ;;
    aarch64) triple=aarch64-linux-android ;;
    armv7) triple=armv7-linux-androideabi ;;
    i686) triple=i686-linux-android ;;
    *) echo "unknown abi: $abi" >&2; exit 2 ;;
  esac
  # rust/rust-toolchain.toml picks the toolchain.
  (cd "$repo/rust" && rustup target add "$triple" >/dev/null)
  export "CFLAGS_${triple//-/_}=--sysroot=$sysroot"
  targets+=(--target "$abi")
done

cd "$desktop"
pnpm install --frozen-lockfile
args=(android build --apk "${targets[@]}")
[ "$profile" = debug ] && args+=(--debug)
# A release library ships without its symbol table: 218 MB -> 157 MB on x86_64 (the Gradle
# release type keeps symbols, and Cargo's release profile is shared with the desktop).
[ "$profile" = release ] && export CARGO_PROFILE_RELEASE_STRIP=symbols
node scripts/tauri.mjs "${args[@]}"

find "$repo/rust/crates/dw-app/gen/android/app/build/outputs/apk" -name '*.apk' -newer "$desktop/package.json" -print
