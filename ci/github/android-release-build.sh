#!/usr/bin/env bash
# release.yml (android): the unsigned release APK for phones (arm64-v8a only), staged as
# OUT_DIR/dashpay-mobile-<version>-android-arm64-unsigned.apk with its SBOM of the Maven libraries it packs,
# OUT_DIR/dashpay-mobile-<version>-android-sbom-gradle.cdx.json (ci/github/android-gradle-sbom.py), and the APK's path
# echoed. The android-sign job signs the APK; the SBOM is published with it.
#
#   ci/github/android-release-build.sh OUT_DIR VERSION
#
# Needs the SDK from ci/github/android-sdk.sh (ANDROID_HOME, NDK_HOME, ANDROID_BUILD_TOOLS), JDK 17 as `java`,
# rustup with rust/rust-toolchain.toml's toolchain, node and pnpm, and the pinned-sources protoc.
# Gradle is pinned three ways, all checked before it runs (ci/github/android-gradle-setup.sh):
#   - the committed wrapper jar must be Gradle's own (its SHA-256 there, from services.gradle.org);
#   - the wrapper downloads exactly the distribution named there and checks its SHA-256 (distributionSha256Sum, written
#     into gradle-wrapper.properties of this checkout only);
#   - every dependency Gradle resolves (plugins, the Android Gradle plugin and aapt2, the libraries in the APK, the
#     Tauri plugins' own) must match ci/android/verification-metadata.xml (Gradle dependency verification, SHA-256),
#     copied into the project for this build only. A new dependency or version fails the build until that file is
#     regenerated (docs/release/MOBILE-CANDIDATES.md).
# The version code comes from ci/github/mobile-version.sh; the version name is VERSION. Both reach the Tauri CLI as
# --config, and DW_BUILD_VERSION the engine. A local run leaves the two Gradle pins in gen/android (the
# distributionSha256Sum line and gradle/verification-metadata.xml): `git checkout` / delete them afterwards.
set -euo pipefail

out=${1:?usage: $0 OUT_DIR VERSION}
version=${2:?usage: $0 OUT_DIR VERSION}

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
gen=$root/rust/crates/dw-app/gen/android
: "${ANDROID_HOME:?run ci/github/android-sdk.sh first}" "${NDK_HOME:?run ci/github/android-sdk.sh first}"
: "${ANDROID_BUILD_TOOLS:?run ci/github/android-sdk.sh first}"

# shellcheck source=ci/github/android-gradle-setup.sh
source "$here/android-gradle-setup.sh"

code=$("$here/mobile-version.sh" code "$version")
config=$(jq -cn --arg v "$version" --argjson c "$code" '{version: $v, bundle: {android: {versionCode: $c}}}')
echo "android-release-build: version $version, versionCode $code" >&2
# What apps/desktop/scripts/android-build.sh does for `release aarch64`, plus the version as a --config argument: the
# CLI reads no TAURI_CONFIG from the environment for the Gradle project's tauri.properties.
sysroot=$(find "$NDK_HOME/toolchains/llvm/prebuilt" -mindepth 2 -maxdepth 2 -name sysroot -type d | head -n 1)
[[ -d "$sysroot" ]] || { echo "::error::android-release-build: no sysroot in $NDK_HOME" >&2; exit 1; }
(cd "$root/rust" && rustup target add aarch64-linux-android >&2)
(cd "$root/apps/desktop" && pnpm install --frozen-lockfile >&2)
# The CLI builds the library, then Gradle asks for the same build: mobile-cargo builds it once (#2520). A second
# thin-LTO link took 16-28 min beside the Gradle daemon, the job's memory peak.
once_dir=$(mktemp -d)
# The CLI asks nothing in CI; a local run of this script needs it too.
(cd "$root/apps/desktop" &&
  CI=true DW_MOBILE_CARGO_ONCE="$once_dir/built" DW_BUILD_VERSION=$version CARGO_PROFILE_RELEASE_STRIP=symbols \
    CFLAGS_aarch64_linux_android="--sysroot=$sysroot" \
    node scripts/tauri.mjs android build --apk --target aarch64 --config "$config" >&2)

apk=$gen/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk
[[ -f "$apk" ]] || { echo "::error::android-release-build: no $apk" >&2; exit 1; }
mkdir -p "$out"
dest="$(cd "$out" && pwd)/dashpay-mobile-$version-android-arm64-unsigned.apk"
cp "$apk" "$dest"
"$here/android-apk-check.sh" "$dest" "$version" unsigned >&2
python3 -I "$here/android-registrar-check.py" "$dest" >&2
python3 -I "$here/android-gradle-sbom.py" "$gen" "$version" "$(dirname "$dest")/dashpay-mobile-$version-android-sbom-gradle.cdx.json"
echo "$dest"
