#!/usr/bin/env bash
# GitHub Actions (release.yml, `flatpak` job) and local builds: build the Flatpak from a release .deb
# with packaging/flatpak/org.dash.wallet.desktop.yml and export it as a single-file bundle.
#
#   ci/github/flatpak-bundle.sh DEB OUT_BUNDLE WORK_DIR VERSION
#
# The GNOME runtime and SDK come from the Flathub remote of the user installation (FLATPAK_USER_DIR
# when set), added here when missing. The build, its repository and flatpak-builder's state stay
# under WORK_DIR. The .deb, and the metainfo with VERSION as its release (ci/github/flatpak-metainfo.sh,
# dated by the commit), are written next to the manifest for the build and removed afterwards
# (.gitignore covers what a killed run leaves).
set -euo pipefail

deb=$(realpath "${1:?usage: $0 DEB OUT_BUNDLE WORK_DIR VERSION}")
out=${2:?}
work=${3:?}
version=${4:?}
app_id=org.dash.wallet.desktop
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir=$(cd "$here/../../packaging/flatpak" && pwd)

mkdir -p "$work" "$(dirname "$out")"
trap 'rm -f "$dir/dashpay-desktop.deb" "$dir/$app_id.metainfo.xml"' EXIT
cp "$deb" "$dir/dashpay-desktop.deb"
"$here/flatpak-metainfo.sh" "$here/../../rust/crates/dw-app/linux/$app_id.metainfo.xml" "$version" \
  "$(git -C "$here" log -1 --format=%cs)" > "$dir/$app_id.metainfo.xml"

# Flathub's shared modules (the tray's libayatana-appindicator) at a pinned commit, next to the manifest.
shared_modules=34add58f536223b780a3c9f077980cdaa51fc81f
rm -rf "$dir/shared-modules"
git init -q "$dir/shared-modules"
fetch() { git -C "$dir/shared-modules" fetch -q --depth 1 https://github.com/flathub/shared-modules.git "$shared_modules"; }
fetch || { echo "flatpak-bundle: shared-modules fetch failed; retrying once" >&2; sleep 10; fetch; }
git -C "$dir/shared-modules" -c advice.detachedHead=false checkout -q FETCH_HEAD

build() {
  flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
  flatpak-builder --user --install-deps-from=flathub --disable-rofiles-fuse --force-clean \
    --state-dir="$work/state" --repo="$work/repo" "$work/build" "$dir/$app_id.yml"
}
# One retry: a Flathub hiccup while pulling the runtime and SDK would otherwise hold up every release.
build || { echo "flatpak-bundle: build failed; retrying once" >&2; build; }
python3 -I "$here/third-party-licenses.py" "$version" "$work/build/files/share/licenses"
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$work/repo" "$out" "$app_id"
echo "flatpak-bundle: $out ($(wc -c <"$out") bytes)" >&2
