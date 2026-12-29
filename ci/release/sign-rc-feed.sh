#!/usr/bin/env bash
# release.yml, dashpay-desktop-rc-feed job (release candidates; docs/release/updater.md): writes one candidate's
# update feed and signs it with CI's candidate updater key. The job builds nothing and installs nothing: this
# script, minisign-sign.py and verify-minisign.py use Bash, jq and the Python 3 standard library only.
#
#   ci/release/sign-rc-feed.sh --version X.Y.Z-rc.N --dist-dir <dir> --mac-archive <file> --out-dir <dir> \
#     [--repo dashpay/dashpay-desktop]
#
# --dist-dir holds the candidate's AppImage and NSIS installer, the very files its release publishes;
# --mac-archive is the notarized app archive macos-sign packed from the signed app
# (dashpay-desktop-<version>-macos-universal.app.tar.gz). The key comes from the environment
# (DASHPAY_DESKTOP_RC_UPDATER_KEY, DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD) and must be the pinned candidate key
# (rust/crates/dw-app/dashpay-desktop-rc-updater.pub), which must not be the stable key in tauri.conf.json.
# Each signature names the version (requireSignedVersion). --out-dir gets latest.json, whose URLs are the
# candidate release's own assets, and the app archive: the two files release-publish.sh adds to the candidate's
# release. Everything is verified against the pinned key before the script succeeds.
# A rehearsal tag (X.Y.Z-signcheck.N) signs the same way; it publishes nothing, and no app offers its version.
set -euo pipefail
umask 022

version=
dist_dir=
mac_archive=
out_dir=
repo=dashpay/dashpay-desktop
while (($#)); do
  case "$1" in
    --version) version=${2:?}; shift 2 ;;
    --dist-dir) dist_dir=${2:?}; shift 2 ;;
    --mac-archive) mac_archive=${2:?}; shift 2 ;;
    --out-dir) out_dir=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    *) echo "sign-rc-feed: unknown option: $1" >&2; exit 1 ;;
  esac
done

die() { echo "::error::sign-rc-feed: $*" >&2; exit 1; }

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
pub="$root/rust/crates/dw-app/dashpay-desktop-rc-updater.pub"
tauri_conf="$root/rust/crates/dw-app/tauri.conf.json"

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-(rc|signcheck)\.[0-9]+$ ]] ||
  die "--version must be a release candidate X.Y.Z-rc.N (or a rehearsal X.Y.Z-signcheck.N): ${version:-<unset>}"
[[ -d "$dist_dir" && -n "$out_dir" ]] || die "--dist-dir must exist and --out-dir is required"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
[[ -n "${DASHPAY_DESKTOP_RC_UPDATER_KEY:-}" ]] ||
  die "DASHPAY_DESKTOP_RC_UPDATER_KEY is not set in the release-signing environment"

linux=dashpay-desktop-$version-linux-x86_64.AppImage
windows=dashpay-desktop-$version-windows-x64-setup.exe
macos=dashpay-desktop-$version-macos-universal.app.tar.gz
[[ "${mac_archive##*/}" == "$macos" ]] || die "--mac-archive must be named $macos"
for f in "$dist_dir/$linux" "$dist_dir/$windows" "$mac_archive"; do
  [[ -f "$f" && ! -L "$f" && -s "$f" ]] || die "missing, empty or symlinked artifact: $f"
done

python3 -I "$root/ci/github/verify-minisign.py" --check-key-only --pubkey "$(cat "$pub")" --distinct-from-tauri "$tauri_conf"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$dist_dir/$linux" "$dist_dir/$windows" "$mac_archive" "$work/"
python3 -I "$here/minisign-sign.py" --pubkey-file "$pub" --version "$version" \
  "$work/$linux" "$work/$windows" "$work/$macos"

sig() { tr -d '\r\n' < "$work/$1.sig"; }
base=https://github.com/$repo/releases/download/v$version
mkdir -p "$out_dir"
jq -n --arg version "$version" --arg notes "https://github.com/$repo/releases/tag/v$version" \
  --arg date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg lu "$base/$linux" --arg ls "$(sig "$linux")" \
  --arg wu "$base/$windows" --arg ws "$(sig "$windows")" \
  --arg mu "$base/$macos" --arg ms "$(sig "$macos")" \
  '{version: $version, notes: $notes, pub_date: $date, platforms: {
    "linux-x86_64-appimage": {url: $lu, signature: $ls},
    "windows-x86_64-nsis": {url: $wu, signature: $ws},
    "darwin-aarch64-app": {url: $mu, signature: $ms},
    "darwin-x86_64-app": {url: $mu, signature: $ms}}}' > "$out_dir/latest.json"
cp "$work/$macos" "$out_dir/$macos"

python3 -I "$root/ci/github/verify-minisign.py" --pubkey "$(cat "$pub")" --latest-json "$out_dir/latest.json" \
  --version "$version" --files-dir "$dist_dir" --files-dir "$out_dir" --repo "$repo"
cat "$out_dir/latest.json"
ls -l "$out_dir"
