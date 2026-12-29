#!/usr/bin/env bash
# The first step of the three app-test workflows (macos-qa.yml, linux-smoke.yml, rc-smoke.yml): what does this run test?
#
#   ci/release/app-test-inputs.sh macos|linux|windows
#
# It reads the run's inputs from the environment and writes the kind of run to $GITHUB_ENV as KIND:
#   release   the published release TAG, as before. SUMS, UPDATE_TO as before
#   build     the files of the Release run BUILD of TAG, before anything is signed or published. FILES is the checksum over them
#   signed    the files that SIGNING, a run of release-sign-stable.yml, signed, or without it the published ones. Windows
#             (CHECK=start, SUMS): the installer's signature, the installation and the first screen. macOS and Linux
#             (UPDATE_TO, MANIFEST): the update from the release TAG, with a stand-in for github.com. MANIFEST is the SHA-256 of
#             the update manifest, which names the checksum of each system's file
#   A Windows run with UPDATE_TO is of kind release too. UPDATE_SHA is the newer version's commit, and UPDATE_SUMS, the checksum of its
#   SHA256SUMS, takes the update from the stand-in, with SIGNING from that run
#
# promotion-gate.sh finds a run by the title that GitHub made from the same inputs, so inputs that contradict each other, or
# that could write another run's title, are refused here.
set -euo pipefail
system=${1:?}
die() { echo "::error::app-test-inputs: $*" >&2; exit 1; }
[[ "$system" =~ ^(macos|linux|windows)$ ]] || die "unknown system '$system'"
tag=${TAG:-} sha=${EXPECTED_SHA:-} sums=${EXPECTED_SUMS:-} build=${BUILD:-} files=${FILES:-} signing=${SIGNING:-}
manifest=${MANIFEST:-} update_to=${UPDATE_TO:-} check=${CHECK:-app}
update_sha=${UPDATE_SHA:-} update_sums=${UPDATE_SUMS:-}

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "tag must be vX.Y.Z or vX.Y.Z-rc.N"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || die "sha must be a full commit SHA"
[[ -z "$sums" || "$sums" =~ ^[0-9a-f]{64}$ ]] || die "sums must be a SHA-256"
[[ -z "$files" || "$files" =~ ^[0-9a-f]{64}$ ]] || die "files must be a SHA-256"
[[ -z "$manifest" || "$manifest" =~ ^[0-9a-f]{64}$ ]] || die "manifest must be a SHA-256"
[[ -z "$build" || "$build" =~ ^[0-9]+$ ]] || die "build must be the ID of a run"
[[ -z "$signing" || "$signing" =~ ^[0-9]+$ ]] || die "signing must be the ID of a run"
[[ -z "$update_to" || "$update_to" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "update_to must be X.Y.Z"
[[ -z "$update_sha" || "$update_sha" =~ ^[0-9a-f]{40}$ ]] || die "update_sha must be a full commit SHA"
[[ -z "$update_sums" || "$update_sums" =~ ^[0-9a-f]{64}$ ]] || die "update_sums must be a SHA-256"
[[ "$check" =~ ^(app|start)$ ]] || die "check must be app or start"
[[ "$check" == app || "$system" == windows ]] || die "only the Windows workflow has a start test"
[[ -z "$manifest" || "$system" != windows ]] || die "the Windows update test takes update_sums, not manifest"
if [[ -n "$update_sha$update_sums" || "$system$update_to" == windows?* ]]; then
  [[ "$system" == windows ]] || die "only the Windows workflow has update_sha and update_sums"
  [[ -n "$update_to" && -n "$update_sha" && "$check" == app ]] || die "the Windows update test needs update_to and update_sha, and no other check"
fi

if [[ -n "$build$files" ]]; then
  [[ -n "$build" && -n "$files" ]] || die "build and files go together"
  [[ -z "$sums$signing$manifest$update_to" && "$check" == app ]] || die "a run of a build's files tests nothing that is signed, published or updated to"
  kind=build
elif [[ -n "$manifest" ]]; then
  [[ -n "$update_to" && -z "$sums" ]] || die "manifest goes with update_to and without sums"
  kind=signed
elif [[ "$check" == start ]]; then
  [[ -n "$sums" ]] || die "the start test needs sums"
  [[ "$tag" != *-* ]] || die "the start test is for the signed installer of a stable version"
  kind=signed
else
  [[ -z "$signing" || -n "$update_sums" ]] || die "signing goes with manifest, or with check=start"
  [[ -z "$sums" || -z "$update_to" ]] || die "with update_to the later steps test the newer version, so the run is no app test of sums"
  kind=release
fi
echo "KIND=$kind" >> "${GITHUB_ENV:?}"
echo "this run tests: $kind"
