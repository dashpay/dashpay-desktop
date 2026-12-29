#!/usr/bin/env bash
# Type-checks and lints dw-app's mobile cfg for Android without Gradle or an
# APK (docs/mobile.md, "Android check"):
#
#   scripts/android-check.sh [check|clippy|all] [abi]
#
# abi: aarch64 (default) or x86_64. Needs ANDROID_HOME with an NDK (or
# NDK_HOME). The C dependencies' build scripts compile with the NDK's clang.
set -euo pipefail

what=${1:-all}
abi=${2:-aarch64}
case "$abi" in
  aarch64) triple=aarch64-linux-android ;;
  x86_64) triple=x86_64-linux-android ;;
  *) echo "usage: $0 [check|clippy|all] [aarch64|x86_64]" >&2; exit 2 ;;
esac
case "$what" in check | clippy | all) ;; *) echo "usage: $0 [check|clippy|all] [aarch64|x86_64]" >&2; exit 2 ;; esac

repo=$(cd "$(dirname "$0")/../../.." && pwd)
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
if [ -z "${NDK_HOME:-}" ]; then
  NDK_HOME=$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1 || true)
fi
[ -n "$NDK_HOME" ] && [ -d "$NDK_HOME" ] || { echo "no NDK under $ANDROID_HOME/ndk; set NDK_HOME" >&2; exit 1; }
bin=$(find "$NDK_HOME/toolchains/llvm/prebuilt" -mindepth 2 -maxdepth 2 -name bin -type d | head -n 1)
sysroot=$(dirname "$bin")/sysroot
api=29
env_triple=${triple//-/_}
export "CC_${env_triple}=$bin/${triple}${api}-clang"
export "CXX_${env_triple}=$bin/${triple}${api}-clang++"
export "AR_${env_triple}=$bin/llvm-ar"
export "CFLAGS_${env_triple}=--sysroot=$sysroot"
upper=$(echo "$env_triple" | tr '[:lower:]' '[:upper:]')
export "CARGO_TARGET_${upper}_LINKER=$bin/${triple}${api}-clang"

cd "$repo/rust"
rustup target add "$triple" >/dev/null
packages=(-p dw-app -p tauri-plugin-dw-device)
if [ "$what" != clippy ]; then
  cargo check "${packages[@]}" --target "$triple" --lib --locked
fi
if [ "$what" != check ]; then
  cargo clippy "${packages[@]}" --target "$triple" --lib --locked --keep-going -- -D warnings
fi
