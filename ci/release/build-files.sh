#!/usr/bin/env bash
# The files of a tag's build before they are signed and published, and one checksum over them. The app tests run on them right
# after the build (macos-qa.yml, linux-smoke.yml, rc-smoke.yml with `build`), and ship.sh names the checksum.
#
#   ci/release/build-files.sh --tag vX.Y.Z --sha COMMIT --run-id RUN --repo owner/name --out DIR
#                             [--files CHECKSUM] [--system macos|windows|linux]
#
# DIR/BUILD-FILES lists the files of the release with their checksums, as the published SHA256SUMS will, sorted by name, with one
# difference: the Windows installer is still unsigned. Nothing else changes after the build of a stable version: the Linux files
# are final, and release.yml signs, notarizes and staples the macOS app itself (macos-signed-<tag>). So promotion-gate.sh can
# make the same list from the published files, by taking the signature off the installer, and it trusts no text.
# The build of a candidate has its final SHA256SUMS already: that is its list.
#
# The checksum of that list goes to stdout; the rest of the output to stderr. With --files, another checksum is refused. With
# --system, that system's files are put in DIR, each with the checksum that the list names.
#
# Nothing is written before the run is a green build of the tag at COMMIT by release.yml, and what the checksums are read
# from has GitHub's attestation of that build. Works in Git Bash on Windows, so no path is given to tar.
set -euo pipefail

tag='' sha='' run='' repo='' out='' files='' system=''
while (($#)); do
  case "$1" in
    --tag) tag=${2:?}; shift 2 ;;
    --sha) sha=${2:?}; shift 2 ;;
    --run-id) run=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    --out) out=${2:?}; shift 2 ;;
    --files) files=${2:?}; shift 2 ;;
    --system) system=${2:?}; shift 2 ;;
    *) echo "build-files: unknown option: $1" >&2; exit 1 ;;
  esac
done
die() { echo "::error::build-files: $*" >&2; exit 1; }
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=ci/release/fetch-lib.sh
source "$here/fetch-lib.sh"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "--tag must be vX.Y.Z or vX.Y.Z-rc.N"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || die "--sha must be a full commit SHA"
[[ "$run" =~ ^[0-9]+$ ]] || die "--run-id must be numeric"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
[[ -z "$files" || "$files" =~ ^[0-9a-f]{64}$ ]] || die "--files must be a SHA-256"
[[ -z "$system" || "$system" =~ ^(macos|windows|linux)$ ]] || die "--system must be macos, windows or linux"
[[ -n "$out" && ! -L "$out" ]] || die "--out must name a directory"
mkdir -p "$out"
[[ -z "$(ls -A "$out")" ]] || die "$out is not empty"
version=${tag#v}
prefix=dashpay-desktop-$version
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

got=$(gh api "repos/$repo/actions/runs/$run" \
  --jq '[.path, .event, .head_branch, .head_sha, .head_repository.full_name, .status, .conclusion] | map(tostring) | join(" ")') || die "cannot read run $run"
[[ "$got" == ".github/workflows/release.yml push $tag $sha $repo completed success" ]] ||
  die "run $run is not a green build of $tag at $sha by release.yml (got: $got)"

attested() { # attested FILE
  regular "$1"
  gh attestation verify "$1" --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" \
    --source-ref "refs/tags/$tag" --source-digest "$sha" >&2 || die "${1##*/} has no attestation from release.yml at $tag"
}

bundle=$prefix-macos-ci-signed.tar
if [[ "$tag" == *-rc.* ]]; then
  artifact "$run" "release-$tag" "$work/release"
  attested "$work/release/SHA256SUMS"
  LC_ALL=C sort -k2 "$work/release/SHA256SUMS" > "$work/BUILD-FILES"
else
  artifact "$run" "unsigned-signing-inputs-$tag" "$work/unsigned"
  attested "$work/unsigned/unsigned.SHA256SUMS"
  artifact "$run" "macos-signed-$tag" "$work/macos"
  attested "$work/macos/$bundle"
  for f in linux-amd64.deb linux-x86_64.AppImage linux-x86_64.flatpak sbom-npm.cdx.json sbom-rust.cdx.json windows-x64-setup.exe; do
    listed "$work/unsigned/unsigned.SHA256SUMS" "$prefix-$f" >> "$work/list"
  done
  for f in "dist/$prefix-macos-universal.dmg" "feed/$prefix-macos-universal.app.tar.gz"; do
    tar -xOf - "$f" < "$work/macos/$bundle" > "$work/${f##*/}" || die "$bundle has no $f"
    regular "$work/${f##*/}"
    echo "$(sha256 < "$work/${f##*/}")  ${f##*/}" >> "$work/list"
  done
  LC_ALL=C sort -k2 "$work/list" > "$work/BUILD-FILES"
fi
sum=$(sha256 < "$work/BUILD-FILES")
[[ -z "$files" || "$files" == "$sum" ]] || die "the files of build $run have the checksum $sum, not $files"

wanted=()
case "$system" in
  macos) wanted=("$prefix-macos-universal.dmg") ;;
  windows) wanted=("$prefix-windows-x64-setup.exe") ;;
  linux) wanted=("$prefix-linux-amd64.deb" "$prefix-linux-x86_64.AppImage") ;;
esac
if ((${#wanted[@]})); then
  mkdir "$work/take"
  if [[ "$tag" == *-rc.* ]]; then from=$work/release
  elif [[ "$system" == macos ]]; then from=$work
  else
    from=$work/dist
    artifact "$run" "dist-$system" "$from"
  fi
  for f in "${wanted[@]}"; do take "$from/$f" "$work/BUILD-FILES" "$work/take"; done
  mv "$work/take"/* "$out/"
fi
cp "$work/BUILD-FILES" "$out/BUILD-FILES"
echo "$sum"
