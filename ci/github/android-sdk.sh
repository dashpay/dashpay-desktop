#!/usr/bin/env bash
# release.yml (android, android-sign): the Android SDK pieces a release APK needs, from Google's zips, each checked
# against the SHA-256 below, unpacked into a fresh SDK directory. Prints ANDROID_HOME, ANDROID_SDK_ROOT, NDK_HOME
# and ANDROID_NDK_HOME lines for $GITHUB_ENV.
#
#   ci/github/android-sdk.sh DEST [all|build-tools]
#
# all (the default) installs the platform, the build tools and the NDK (the android job); build-tools installs only
# the build tools (zipalign, apksigner, aapt2: android-sign). The runner image's own SDK is never used, and no
# sdkmanager runs: it would trust whatever Google's repository index says at the time. There are no licence files in
# DEST, so the Android Gradle plugin cannot download a missing piece itself; it fails instead.
# Google publishes SHA-1s in https://dl.google.com/android/repository/repository2-3.xml; the SHA-256s below were
# computed once from the zips that matched them. A new version needs its file name, directory and SHA-256 here.
set -euo pipefail

dest=${1:?usage: $0 DEST [all|build-tools]}
what=${2:-all}
case "$what" in all | build-tools) ;; *) echo "usage: $0 DEST [all|build-tools]" >&2; exit 2 ;; esac

base=https://dl.google.com/android/repository
# zip, its SHA-256, where it goes under DEST (the zip's single top directory becomes this one).
build_tools=(build-tools_r36_linux.zip 5d9ac77fb6ff43d9da518a337b4fcf8f9097113df531d99ccefe80ef7ce8250b build-tools/36.0.0)
platform=(platform-36_r02.zip 37607369a28c5b640b3a7998868d45898ebcb777565a0e85f9acf36f29631d2e platforms/android-36)
ndk=(android-ndk-r27b-linux.zip 33e16af1a6bbabe12cad54b2117085c07eab7e4fa67cdd831805f0e94fd826c1 ndk/27.1.12297006)

[[ "$(uname -s)/$(uname -m)" == Linux/x86_64 ]] || { echo "android-sdk: Linux x86_64 only" >&2; exit 1; }
mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

install() {
  local zip=$1 sha=$2 dir=$3 got top
  echo "android-sdk: $zip -> $dir" >&2
  curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 --connect-timeout 30 --max-time 900 --retry-max-time 1800 \
    -o "$work/$zip" "$base/$zip"
  got=$(sha256sum <"$work/$zip")
  [[ "${got%% *}" == "$sha" ]] || { echo "::error::android-sdk: SHA-256 mismatch for $zip: ${got%% *}, pinned $sha" >&2; exit 1; }
  rm -rf "$work/x"
  mkdir "$work/x"
  unzip -q "$work/$zip" -d "$work/x"
  top=$(find "$work/x" -mindepth 1 -maxdepth 1)
  [[ $(wc -l <<<"$top") -eq 1 && -d "$top" ]] || { echo "::error::android-sdk: $zip has more than one top directory" >&2; exit 1; }
  [[ ! -e "$dest/$dir" ]] || { echo "::error::android-sdk: $dest/$dir exists" >&2; exit 1; }
  mkdir -p "$(dirname "$dest/$dir")"
  mv "$top" "$dest/$dir"
  rm -f "$work/$zip"
}

install "${build_tools[@]}"
if [[ "$what" == all ]]; then
  install "${platform[@]}"
  install "${ndk[@]}"
  echo "NDK_HOME=$dest/${ndk[2]}"
  echo "ANDROID_NDK_HOME=$dest/${ndk[2]}"
fi
echo "ANDROID_HOME=$dest"
echo "ANDROID_SDK_ROOT=$dest"
echo "ANDROID_BUILD_TOOLS=$dest/${build_tools[2]}"
