#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

scripts="$work/repo/ci/github"
bundles="$work/repo/rust/target/release/bundle"
mkdir -p "$scripts" "$bundles"/{deb,appimage} "$work/bin" "$work/pkg"/{DEBIAN,usr/share}
cp "$here"/{release-stage,linux-package-version,release-version}.sh "$scripts/"
# The version these cases tag, whatever the app's is now.
mkdir -p "$work/repo/rust/crates/dw-app"
printf '{\n  "version": "1.0.0",\n}\n' > "$work/repo/rust/crates/dw-app/tauri.conf.json"
# These stand-in bundles hold only a version; third-party-licenses-test.py tests the notice check.
printf 'import sys\nassert sys.argv[1] in sys.argv[2] and len(sys.argv) == 3\n' > "$scripts/third-party-licenses.py"
cat > "$work/bin/pnpm" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$@" > "$TAURI_TEST_ARGS"
if [[ -n "${TAURI_TEST_METAINFO_COPY:-}" ]]; then
  key=/usr/share/metainfo/org.dash.wallet.desktop.metainfo.xml
  deb_src=$(jq -Rrs --arg k "$key" '[split("\n")[] | select(startswith("{")) | fromjson | .bundle.linux.deb.files[$k] // empty] | first // empty' "$TAURI_TEST_ARGS")
  rpm_src=$(jq -Rrs --arg k "$key" '[split("\n")[] | select(startswith("{")) | fromjson | .bundle.linux.rpm.files[$k] // empty] | first // empty' "$TAURI_TEST_ARGS")
  [[ -n "$deb_src" && "$deb_src" == "$rpm_src" && -f "$deb_src" ]]
  cp "$deb_src" "$TAURI_TEST_METAINFO_COPY"
fi
SH
chmod +x "$work/bin/pnpm"

deb_versions=()
rpm_versions=()
packages=()
versions=(1.0.0-rc.3 1.0.0-rc.4 1.0.0)
for expected in "${versions[@]}"; do
  envfile="$work/version-env"
  : > "$envfile"
  GITHUB_ENV="$envfile" GITHUB_REF_TYPE=tag GITHUB_REF_NAME="v$expected" "$scripts/release-version.sh"
  version=$(sed -n 's/^VERSION=//p' "$envfile")
  [[ "$version" == "$expected" ]]

  cat > "$work/pkg/DEBIAN/control" <<EOF
Package: package-version-test
Version: 1.0.0
Architecture: all
Maintainer: Package version test <nobody@example.org>
Description: Package version test
EOF
  printf '%s\n' "$version" > "$work/pkg/usr/share/package-version-test"
  source_deb="$bundles/deb/Package Version Test_1.0.0_all.deb"
  dpkg-deb -Zgzip --root-owner-group --build "$work/pkg" "$source_deb" >/dev/null
  deb=$("$scripts/release-stage.sh" "$work/dist" "$version" linux-amd64.deb 'release/bundle/deb/*.deb')
  packages+=("$deb")
  deb_versions+=("$(dpkg-deb -f "$deb" Version)")
  cmp <(ar p "$source_deb" data.tar.gz) <(ar p "$deb" data.tar.gz)
  diff -u <(dpkg-deb -f "$source_deb" | sed '/^Version: /d') <(dpkg-deb -f "$deb" | sed '/^Version: /d')

  source_appimage="$bundles/appimage/Package Version Test_1.0.0_amd64.AppImage"
  printf '%s\n' "$version" > "$source_appimage"
  appimage=$("$scripts/release-stage.sh" "$work/dist" "$version" linux-x86_64.AppImage 'release/bundle/appimage/*.AppImage')
  [[ "$appimage" == *-"$version"-linux-x86_64.AppImage ]]
  cmp "$source_appimage" "$appimage"

  env PATH="$work/bin:$PATH" TAURI_TEST_ARGS="$work/tauri-args" \
    TAURI_TEST_METAINFO_COPY="$work/deb-metainfo-$version.xml" DW_BUILD_VERSION="$version" \
    DW_ENABLE_UPDATER=0 TAURI_SIGNING_PRIVATE_KEY= "$here/tauri-build.sh" --bundles rpm
  rpm_release=$(jq -Rrs '[split("\n")[] | select(startswith("{")) | fromjson | .bundle.linux.rpm.release // empty] | first // "1"' "$work/tauri-args")
  rpm_versions+=("1.0.0-$rpm_release")
  metainfo_tmp=$(jq -Rrs --arg k /usr/share/metainfo/org.dash.wallet.desktop.metainfo.xml \
    '[split("\n")[] | select(startswith("{")) | fromjson | .bundle.linux.deb.files[$k] // empty] | first // empty' "$work/tauri-args")
  [[ -n "$metainfo_tmp" && ! -e "$metainfo_tmp" ]]
  commit_date=$(git -C "$here" log -1 --format=%cs)
  deb_metainfo="$here/../../rust/crates/dw-app/linux/deb/org.dash.wallet.desktop.metainfo.xml"
  [[ $(grep -c '<release ' "$work/deb-metainfo-$version.xml") == 1 ]]
  grep -qxF "    <release version=\"$version\" date=\"$commit_date\"/>" "$work/deb-metainfo-$version.xml"
  diff <(grep -v '<release ' "$deb_metainfo") <(grep -v '<release ' "$work/deb-metainfo-$version.xml")
  if command -v appstreamcli >/dev/null; then
    appstreamcli validate --no-net --pedantic "$work/deb-metainfo-$version.xml" >/dev/null
  fi
done

[[ "${deb_versions[*]}" == '1.0.0~rc.3 1.0.0~rc.4 1.0.0' ]]
dpkg --compare-versions "${deb_versions[0]}" lt "${deb_versions[1]}"
dpkg --compare-versions "${deb_versions[1]}" lt "${deb_versions[2]}"
printf 'Debian version order: %s < %s < %s\n' "${deb_versions[@]}"

[[ "${rpm_versions[*]}" == '1.0.0-0.rc.3 1.0.0-0.rc.4 1.0.0-1' ]]
if command -v rpm >/dev/null; then
  [[ $(rpm --eval "%{lua:print(rpm.vercmp('${rpm_versions[0]}', '${rpm_versions[1]}') < 0)}") == true ]]
  [[ $(rpm --eval "%{lua:print(rpm.vercmp('${rpm_versions[1]}', '${rpm_versions[2]}') < 0)}") == true ]]
  printf 'RPM version order: %s < %s < %s\n' "${rpm_versions[@]}"
else
  echo 'RPM comparison skipped (rpm is unavailable)'
fi

root="$work/installed"
mkdir -p "$root/var/lib/dpkg"
touch "$root/var/lib/dpkg/status"
for i in "${!packages[@]}"; do
  dpkg --force-not-root --root="$root" --log="$work/dpkg.log" --install "${packages[i]}"
  installed=$(dpkg-query --admindir="$root/var/lib/dpkg" -W -f='${Version}' package-version-test)
  [[ "$installed" == "${deb_versions[i]}" ]]
  [[ $(cat "$root/usr/share/package-version-test") == "${versions[i]}" ]]
done
printf 'Debian install and upgrades: %s -> %s -> %s\n' "${deb_versions[@]}"

for metainfo in \
  "$here/../../rust/crates/dw-app/linux/org.dash.wallet.desktop.metainfo.xml" \
  "$here/../../rust/crates/dw-app/linux/deb/org.dash.wallet.desktop.metainfo.xml"; do
  for version in "${versions[@]}" 1.0.0-dev.57.g1a2b3c4; do
    "$here/flatpak-metainfo.sh" "$metainfo" "$version" 2026-12-03 > "$work/metainfo.xml"
    [[ $(grep -c '<release ' "$work/metainfo.xml") == 1 ]]
    grep -qxF "    <release version=\"$version\" date=\"2026-12-03\"/>" "$work/metainfo.xml"
    diff <(grep -v '<release ' "$metainfo") <(grep -v '<release ' "$work/metainfo.xml")
    if command -v appstreamcli >/dev/null; then
      appstreamcli validate --no-net --pedantic "$work/metainfo.xml" >/dev/null
    fi
  done
done
metainfo="$here/../../rust/crates/dw-app/linux/org.dash.wallet.desktop.metainfo.xml"
refused() { ! "$here/flatpak-metainfo.sh" "$@" > /dev/null 2>&1 || { echo "flatpak-metainfo.sh accepted $*" >&2; exit 1; }; }
for bad in '1.0.0"/>' 'v1.0.0' ''; do refused "$metainfo" "$bad" 2026-12-03; done
refused "$metainfo" 1.0.0 '2026-12-03"'
refused "$here/flatpak-bundle.sh" 1.0.0 2026-12-03
echo "AppStream metainfo (Flatpak and deb/rpm): one <release> per version: ${versions[*]} 1.0.0-dev.57.g1a2b3c4"
