#!/usr/bin/env bash
# The release signer's macOS step for a stable tag whose app CI signed (docs/release/SIGNING.md, step 3): fetches what
# release.yml's macos-sign job made with CI's Developer ID, instead of signing on the Mac.
#
#   ci/release/fetch-ci-macos.sh \
#     --tag v1.0.0 \
#     --tag-sha <40-hex-commit-from-local-signed-tag> \
#     --run-id <actions-run-id> \
#     --repo dashpay/dashpay-desktop \
#     --unsigned-dir <dir from fetch-unsigned.sh> \
#     --sigs-dir <dir from fetch-unsigned.sh> \
#     --out-dir <dir>
#
# The run's artifact macos-signed-<tag> holds one file, dashpay-desktop-<version>-macos-ci-signed.tar, which the run's
# publish job attested. This script writes nothing until:
#   1. run --run-id is a successful push of --tag on --repo, building --tag-sha, in release.yml;
#   2. that tar passes `gh attestation verify` against release.yml at refs/tags/<tag> and <tag-sha>;
#   3. the tar holds only osx/DashPay Desktop.app/ (the detached signature), the signed .dmg and the notarized
#      .app.tar.gz, as regular files;
#   4. the detached signature, applied to the unsigned app that fetch-unsigned.sh verified, packs to exactly the
#      .app.tar.gz from the tar (so the signed app is CI's attested unsigned build plus that signature).
# Then it writes <sigs-dir>/osx/, <out-dir>/dist/<dmg> and <out-dir>/feed/<app.tar.gz>, where sign-macos.sh would
# have, and never over an existing one. release-attach.sh checks all of it again, the dmg's Developer ID, notarization,
# staple and interior app included, in release-publish-signed.yml's dry run and before anything is published.
set -euo pipefail
umask 077

tag=
tag_sha=
run_id=
repo=dashpay/dashpay-desktop
unsigned_dir=
sigs_dir=
out_dir=

while (($#)); do
  case "$1" in
    --tag) tag=${2:?}; shift 2 ;;
    --tag-sha) tag_sha=${2:?}; shift 2 ;;
    --run-id) run_id=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    --unsigned-dir) unsigned_dir=${2:?}; shift 2 ;;
    --sigs-dir) sigs_dir=${2:?}; shift 2 ;;
    --out-dir) out_dir=${2:?}; shift 2 ;;
    *) echo "fetch-ci-macos: unknown option: $1" >&2; exit 1 ;;
  esac
done

die() { echo "fetch-ci-macos: $*" >&2; exit 1; }

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--tag must be a stable vX.Y.Z (a candidate's CI-signed dmg is published by release.yml itself)"
[[ "$tag_sha" =~ ^[0-9a-fA-F]{40}$ ]] || die "--tag-sha must be a 40-hex commit SHA from your locally verified signed tag"
[[ "$run_id" =~ ^[0-9]+$ ]] || die "--run-id must be numeric"
[[ -n "$unsigned_dir" && -n "$sigs_dir" && -n "$out_dir" ]] || die "--unsigned-dir, --sigs-dir and --out-dir are required"
command -v gh >/dev/null 2>&1 || die "gh CLI is required"
command -v jq >/dev/null 2>&1 || die "jq is required"

version=${tag#v}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
detached_sig="$here/../github/macos-detached-sig.py"
bundle="dashpay-desktop-$version-macos-ci-signed.tar"
dmg_name="dashpay-desktop-$version-macos-universal.dmg"
app_tar_name="dashpay-desktop-$version-macos-universal.app.tar.gz"
unsigned_tar="$unsigned_dir/dashpay-desktop-$version-macos-unsigned.tar.gz"
unsigned_sums="$unsigned_dir/unsigned.SHA256SUMS"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}

# The unsigned app is the one fetch-unsigned.sh verified, unchanged since.
[[ -f "$unsigned_tar" && ! -L "$unsigned_tar" ]] || die "missing $unsigned_tar (run ci/release/fetch-unsigned.sh first)"
[[ -f "$unsigned_sums" && ! -L "$unsigned_sums" ]] || die "missing $unsigned_sums (run ci/release/fetch-unsigned.sh first)"
cmp -s "$unsigned_sums" "$sigs_dir/unsigned.SHA256SUMS" || die "$unsigned_sums differs from $sigs_dir/unsigned.SHA256SUMS"
want_tar_sha=$(awk -v f="${unsigned_tar##*/}" '$2 == f { print $1; exit }' "$unsigned_sums")
[[ "$want_tar_sha" =~ ^[0-9a-f]{64}$ ]] || die "${unsigned_tar##*/} is not listed in $unsigned_sums"
[[ "$(sha256 "$unsigned_tar")" == "$want_tar_sha" ]] || die "${unsigned_tar##*/} changed since fetch-unsigned.sh verified it"

check_targets_absent() {
  local target
  for target in "$sigs_dir/osx" "$out_dir/dist/$dmg_name" "$out_dir/feed/$app_tar_name"; do
    [[ ! -e "$target" && ! -L "$target" ]] ||
      die "$target already exists: the macOS signature was made already (sign-macos.sh?); start from a fresh work directory"
  done
}
check_targets_absent

want_sha=$(printf '%s' "$tag_sha" | tr '[:upper:]' '[:lower:]')
run_json=$(gh api "repos/$repo/actions/runs/$run_id")
[[ "$(jq -r '.path // empty' <<<"$run_json")" == ".github/workflows/release.yml" ]] || die "run $run_id is not a release.yml run"
[[ "$(jq -r '.event // empty' <<<"$run_json")" == push ]] || die "run $run_id was not started by a push"
[[ "$(jq -r '.head_branch // empty' <<<"$run_json")" == "$tag" ]] || die "run $run_id did not build $tag"
[[ "$(jq -r '.head_sha // empty' <<<"$run_json" | tr '[:upper:]' '[:lower:]')" == "$want_sha" ]] ||
  die "run $run_id built another commit than the locally verified $want_sha"
[[ "$(jq -r '.head_repository.full_name // empty' <<<"$run_json")" == "$repo" ]] || die "run $run_id is not from $repo"
[[ "$(jq -r '.conclusion // empty' <<<"$run_json")" == success ]] || die "run $run_id did not succeed"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/stage" "$work/ci" "$work/unsigned" "$work/roundtrip"

echo "fetch-ci-macos: downloading macos-signed-$tag from run $run_id"
gh run download "$run_id" --repo "$repo" -n "macos-signed-$tag" -D "$work/stage"
[[ "$(ls -A "$work/stage")" == "$bundle" && -f "$work/stage/$bundle" && ! -L "$work/stage/$bundle" ]] ||
  die "macos-signed-$tag must hold exactly $bundle (got: $(find "$work/stage" -mindepth 1 -maxdepth 1 -exec basename {} \; | tr '\n' ' '))"

gh attestation verify "$work/stage/$bundle" \
  --repo "$repo" \
  --signer-workflow "$repo/.github/workflows/release.yml" \
  --source-ref "refs/tags/$tag" \
  --source-digest "$want_sha"

python3 -I - "$work/stage/$bundle" "$work/ci" "$dmg_name" "$app_tar_name" <<'PY'
import os, sys, tarfile
from pathlib import PurePosixPath

src, dest, dmg, app_tar = sys.argv[1:5]
app = "osx/DashPay Desktop.app"
wanted = {f"dist/{dmg}", f"feed/{app_tar}"}
seen = {}
with tarfile.open(src, "r:") as tf:
    for m in tf.getmembers():
        p = PurePosixPath(m.name)
        if p.is_absolute() or ".." in p.parts or not p.parts:
            raise SystemExit(f"fetch-ci-macos: refusing path {m.name!r}")
        name = str(p)
        if m.isdir():
            if name not in ("osx", "dist", "feed", app) and not name.startswith(app + "/"):
                raise SystemExit(f"fetch-ci-macos: unexpected directory {name!r}")
            continue
        if not m.isreg():
            raise SystemExit(f"fetch-ci-macos: refusing {name!r}: not a regular file")
        if name not in wanted and not name.startswith(app + "/"):
            raise SystemExit(f"fetch-ci-macos: unexpected file {name!r}")
        if name in seen:
            raise SystemExit(f"fetch-ci-macos: {name!r} is in the archive twice")
        seen[name] = m
    missing = sorted((wanted | {f"{app}/manifest.json"}) - seen.keys())
    if missing:
        raise SystemExit(f"fetch-ci-macos: the archive lacks {missing}")
    for name, m in seen.items():
        out = os.path.join(dest, name)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        with tf.extractfile(m) as f_in, open(out, "xb") as f_out:
            f_out.write(f_in.read())
PY

echo "fetch-ci-macos: checking the detached signature against the attested unsigned app"
tar -xzf "$unsigned_tar" -C "$work/unsigned"
[[ -d "$work/unsigned/DashPay Desktop.app" ]] || die "${unsigned_tar##*/} did not contain DashPay Desktop.app"
python3 -I "$detached_sig" apply "$work/unsigned/DashPay Desktop.app" "$work/ci/osx/DashPay Desktop.app" \
  "$work/roundtrip/DashPay Desktop.app"
python3 -I "$detached_sig" pack-app "$work/roundtrip/DashPay Desktop.app" "$work/roundtrip/$app_tar_name"
cmp -s "$work/roundtrip/$app_tar_name" "$work/ci/feed/$app_tar_name" ||
  die "$app_tar_name is not the attested unsigned app with CI's detached signature"

check_targets_absent
mkdir -p "$sigs_dir" "$out_dir/dist" "$out_dir/feed"
mkdir "$sigs_dir/osx"
cp -R "$work/ci/osx/." "$sigs_dir/osx/"
cp "$work/ci/dist/$dmg_name" "$out_dir/dist/$dmg_name"
cp "$work/ci/feed/$app_tar_name" "$out_dir/feed/$app_tar_name"
echo "fetch-ci-macos: done"
echo "  detached sigs: $sigs_dir/osx/DashPay Desktop.app"
echo "  signed .dmg:   $out_dir/dist/$dmg_name"
echo "  updater tar:   $out_dir/feed/$app_tar_name"
