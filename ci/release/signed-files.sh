#!/usr/bin/env bash
# The signed files of a stable version, from its signing run while they are being published, or from its release.
#
#   ci/release/signed-files.sh --tag vX.Y.Z --repo owner/name --out DIR [--signing RUN] [--sums CHECKSUM] [--manifest CHECKSUM]
#                              [--system macos|windows|linux]
#
# DIR gets SHA256SUMS, stable-update.json and their signatures. With --system it also gets the file that an installed copy on
# that system downloads: the macOS app archive, the AppImage or the Windows installer. --sums and --manifest are the SHA-256 that
# SHA256SUMS and stable-update.json must have; --system needs one of them, and Windows --sums.
#
# With --signing, the run must be a green one of release-sign-stable.yml on main for the tag's commit, which is what
# release-publish-signed.yml asks before it publishes from it. The files come from there and from the build it names. The
# installer is put together here from the unsigned one and its signature. Whatever the way, each file must have the checksum
# that SHA256SUMS lists. On macOS and Linux its PGP signature must be the pinned release key's; on Windows only --sums
# holds it, because no gpg is taken for granted there. Works in Git Bash on Windows, so no path is given to tar.
set -euo pipefail

tag='' repo='' out='' signing='' sums='' manifest='' system=''
while (($#)); do
  case "$1" in
    --tag) tag=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    --out) out=${2:?}; shift 2 ;;
    --signing) signing=${2:?}; shift 2 ;;
    --sums) sums=${2:?}; shift 2 ;;
    --manifest) manifest=${2:?}; shift 2 ;;
    --system) system=${2:?}; shift 2 ;;
    *) echo "signed-files: unknown option: $1" >&2; exit 1 ;;
  esac
done
die() { echo "::error::signed-files: $*" >&2; exit 1; }
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=ci/release/fetch-lib.sh
source "$here/fetch-lib.sh"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--tag must be a stable vX.Y.Z"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
[[ -z "$signing" || "$signing" =~ ^[0-9]+$ ]] || die "--signing must be the ID of a run"
[[ -z "$sums" || "$sums" =~ ^[0-9a-f]{64}$ ]] || die "--sums must be a SHA-256"
[[ -z "$manifest" || "$manifest" =~ ^[0-9a-f]{64}$ ]] || die "--manifest must be a SHA-256"
[[ -z "$system" || "$system" =~ ^(macos|windows|linux)$ ]] || die "--system must be macos, windows or linux"
[[ -z "$system" || -n "$sums$manifest" ]] || die "--system needs --sums or --manifest"
[[ "$system" != windows || -n "$sums" ]] || die "--system windows needs --sums"
[[ -n "$out" && ! -L "$out" ]] || die "--out must name a directory"
mkdir -p "$out"
[[ -z "$(ls -A "$out")" ]] || die "$out is not empty"
python=$(command -v python3 || command -v python) || die "there is no python3"
version=${tag#v}
prefix=dashpay-desktop-$version
case "$system" in
  macos) file=$prefix-macos-universal.app.tar.gz ;;
  windows) file=$prefix-windows-x64-setup.exe ;;
  linux) file=$prefix-linux-x86_64.AppImage ;;
  *) file= ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/got" "$work/take" "$work/sigs"

if [[ -n "$signing" ]]; then
  sha=$(gh api "repos/$repo/commits/$tag" --jq .sha) || die "cannot read the commit of $tag"
  [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || die "cannot read the commit of $tag"
  got=$(gh api "repos/$repo/actions/runs/$signing" \
    --jq '[.path, .event, .head_branch, .head_sha, .status, .conclusion, .display_title] | map(tostring) | join(" ")') || die "cannot read run $signing"
  want="^\.github/workflows/release-sign-stable\.yml workflow_dispatch main ([0-9a-f]{40}) completed success Sign ${tag//./\\.} at $sha for a pre-release, build ([0-9]+), Windows signature "
  [[ "$got" =~ $want ]] || die "run $signing is not a green signing run of $tag at $sha for a pre-release (got: $got)"
  head=${BASH_REMATCH[1]} build=${BASH_REMATCH[2]}
  state=$(gh api "repos/$repo/compare/main...$head" --jq .status) || die "cannot tell whether run $signing ran on main"
  [[ "$state" =~ ^(identical|behind)$ ]] || die "run $signing did not run on a commit of main"

  artifact "$signing" "stable-signed-$tag" "$work/signed"
  regular "$work/signed/signatures.tar"
  "$python" -I "$here/../github/unpack-signatures.py" "$work/signed/signatures.tar" "$work/sigs" >&2
  for f in SHA256SUMS SHA256SUMS.asc stable/stable-update.json stable/stable-update.json.asc; do
    regular "$work/sigs/sigs/$f"
    mv "$work/sigs/sigs/$f" "$work/got/"
  done
else
  gh release download "$tag" --repo "$repo" -D "$work/got" -p SHA256SUMS -p SHA256SUMS.asc -p stable-update.json -p stable-update.json.asc \
    ${file:+-p "$file"} >&2 || die "cannot download the files of the release $tag"
fi
for f in SHA256SUMS SHA256SUMS.asc stable-update.json stable-update.json.asc; do regular "$work/got/$f"; done
got=$(sha256 < "$work/got/SHA256SUMS")
[[ -z "$sums" || "$got" == "$sums" ]] || die "SHA256SUMS of $tag is $got, not $sums"
got=$(sha256 < "$work/got/stable-update.json")
[[ -z "$manifest" || "$got" == "$manifest" ]] || die "stable-update.json of $tag is $got, not $manifest"

if [[ "$system" == windows ]]; then
  echo "NOT CHECKED here: the PGP signature of SHA256SUMS. The macOS and Linux runs check it, and so did the signing run" >&2
else
  pinned=$("$python" -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["pgp_fingerprint"])' "$here/../../docs/release/signing-identities.json")
  [[ "$pinned" =~ ^[0-9A-F]{40}$ ]] || die "no release key is pinned"
  gpg --batch --dearmor < "$here/../../docs/release/release-key.asc" > "$work/ring.gpg"
  gpgv --status-fd 1 --keyring "$work/ring.gpg" "$work/got/SHA256SUMS.asc" "$work/got/SHA256SUMS" > "$work/pgp" 2>&1 ||
    { cat "$work/pgp" >&2; die "the PGP signature of SHA256SUMS does not verify"; }
  grep -qE "^\[GNUPG:\] VALIDSIG ([^ ]+ )+$pinned\$" "$work/pgp" || die "SHA256SUMS is not signed with the pinned release key"
  echo "SHA256SUMS: signed with the release key $pinned" >&2
fi

if [[ -n "$file" ]]; then
  if [[ -n "$signing" ]]; then
    case "$system" in
      macos)
        artifact "$build" "macos-signed-$tag" "$work/build"
        regular "$work/build/$prefix-macos-ci-signed.tar"
        tar -xOf - "feed/$file" < "$work/build/$prefix-macos-ci-signed.tar" > "$work/got/$file"
        ;;
      windows)
        artifact "$build" dist-windows "$work/build"
        regular "$work/build/$file"
        regular "$work/sigs/sigs/win/$file.pem"
        "$python" -I "$here/pe-signature.py" attach "$work/build/$file" "$work/sigs/sigs/win/$file.pem" "$work/got/$file"
        ;;
      linux)
        artifact "$build" dist-linux "$work/build"
        regular "$work/build/$file"
        mv "$work/build/$file" "$work/got/"
        ;;
    esac
  fi
  take "$work/got/$file" "$work/got/SHA256SUMS" "$work/take"
fi
for f in SHA256SUMS SHA256SUMS.asc stable-update.json stable-update.json.asc; do mv "$work/got/$f" "$work/take/"; done
mv "$work/take"/* "$out/"
