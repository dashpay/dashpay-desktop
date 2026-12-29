#!/usr/bin/env bash
# ci.yml (android-check): does the phone app still compile for Android? No library is linked and no APK is packed; the
# release run and the nightly do that (ci/github/android-release-build.sh).
#
#   ci/github/android-compile-check.sh
#
# 1. apps/desktop/scripts/android-check.sh clippy: dw-app and the device plugin for aarch64-linux-android. Clippy
#    reports every error `cargo check` would, so there is no second pass for it. The build scripts also write what
#    `tauri android build` would: the project's plugin list and the generated Kotlin the app's own code extends.
# 2. Gradle, with the release build's pins (android-gradle-setup.sh): the app's and the device plugin's Kotlin, the
#    Tauri plugins they use, and the device plugin's unit tests.
#
# Needs what android-release-build.sh needs, but node and pnpm. A local run leaves the same files in gen/android.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
gen=$root/rust/crates/dw-app/gen/android
: "${ANDROID_HOME:?run ci/github/android-sdk.sh first}" "${NDK_HOME:?run ci/github/android-sdk.sh first}"

package=org.dash.wallet.mobile
kotlin=$gen/app/src/main/java/${package//.//}/generated
mkdir -p "$kotlin"
TAURI_ANDROID_PROJECT_PATH=$gen WRY_ANDROID_PACKAGE=$package WRY_ANDROID_LIBRARY=dw_app \
  WRY_ANDROID_KOTLIN_FILES_OUT_DIR=$kotlin "$root/apps/desktop/scripts/android-check.sh" clippy
for f in "$gen/tauri.settings.gradle" "$gen/app/tauri.build.gradle.kts" "$kotlin/TauriActivity.kt" "$kotlin/WryActivity.kt"; do
  [[ -s "$f" ]] || { echo "::error::android-compile-check: the Rust build scripts did not write $f" >&2; exit 1; }
done

# shellcheck source=ci/github/android-gradle-setup.sh
source "$here/android-gradle-setup.sh"
(cd "$gen" && ./gradlew --no-configuration-cache --console=plain --continue \
  :app:compileUniversalDebugKotlin :tauri-plugin-dw-device:testDebugUnitTest)
# Gradle passes a test task that finds no tests in some setups; the report says how many ran.
ran=$(find "$root/rust/crates/tauri-plugin-dw-device/android/build/test-results/testDebugUnitTest" -name 'TEST-*.xml' \
  -exec grep -ho '<testcase ' {} + | wc -l)
((ran > 0)) || { echo "::error::android-compile-check: the device plugin's unit tests did not run" >&2; exit 1; }
echo "android-compile-check: Rust and Kotlin compile for Android; $((ran)) unit tests of the device plugin passed"
