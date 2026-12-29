#!/usr/bin/env bash
# The Windows signature of a stable tag, made with the YubiKey (docs/release/STABLE-SIGNING.md, "Ship a version", step 2).
# Downloads and checks the tag's build, signs its installer and pushes the detached signature to detached-sigs/<tag>.
#
#   ci/release/windows-signature.sh vX.Y.Z --run-id <release.yml run> --repo owner/name [--again]
#
# Run it on the machine that has the YubiKey. It asks for the PIV PIN, once: when the branch holds a valid signature of this
# build already, it only names it, and when the push fails, it keeps the signature and says how to push it. --again signs
# although the branch holds one that is not valid for this build.
#
# This is the one step of a release that knows who holds the Windows key: whatever replaces it only has to push the same file
# to the same branch, and ship.sh goes on from there.
set -euo pipefail
tag=${1:?name the tag}
shift
run_id='' repo='' again=0
while (($#)); do
  case "$1" in
    --run-id) run_id=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    --again) again=1; shift ;;
    *) echo "windows-signature: unknown option: $1" >&2; exit 1 ;;
  esac
done
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && "$run_id" =~ ^[0-9]+$ && -n "$repo" ]] || { echo "usage: $0 vX.Y.Z --run-id N --repo owner/name [--again]" >&2; exit 1; }
die() { echo "windows-signature: $*" >&2; exit 1; }
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
git fetch --quiet origin "+refs/tags/$tag:refs/tags/$tag" '+refs/heads/main:refs/remotes/origin/main'
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# GitHub's "Verified" only says that the key belongs to some account, so what is signed must be on main in any case: a tag beside
# main builds with its own commit's workflow, and a signature of that build could be attached by anybody.
sha=$(git rev-parse "refs/tags/$tag^{commit}")
git merge-base --is-ancestor "$sha" refs/remotes/origin/main || die "$tag names $sha, which is not on main"
# Signed by a key that this machine knows, or else by one that GitHub knows as the tagger's.
if ! git verify-tag "$tag" 2> "$work/tag"; then
  verified=$(gh api "repos/$repo/git/tags/$(git rev-parse "refs/tags/$tag")" --jq .verification.verified) || verified=
  [[ "$verified" == true ]] || { cat "$work/tag" >&2; die "neither this machine nor GitHub knows the key that signed $tag"; }
fi
ci/release/fetch-unsigned.sh --tag "$tag" --tag-sha "$sha" --run-id "$run_id" --repo "$repo" --unsigned-dir "$work/unsigned" --sigs-dir "$work/sigs"

# valid_there: is the tip of the branch a signature of this build by the pinned publisher, as the signing job will check it?
# The tip goes to `tip`, empty when there is no branch. Status 2 when the branch cannot be read.
valid_there() {
  local line
  line=$(git ls-remote origin "refs/heads/detached-sigs/$tag") || return 2
  tip=${line%%[[:space:]]*}
  [[ -n "$tip" ]] || return 1
  git fetch --quiet origin "refs/heads/detached-sigs/$tag" || return 2
  rm -rf "$work/there" && mkdir -p "$work/there/sigs" && cp "$work/unsigned/unsigned.SHA256SUMS" "$work/there/sigs/"
  ci/release/fetch-windows-signature.sh --repo-url "$(git remote get-url origin)" --commit "$tip" --tag "$tag" \
    --unsigned-dir "$work/unsigned" --sigs-dir "$work/there/sigs" --out-dir "$work/there/out" &&
    ci/github/windows-verify-pinned.sh --exe "$work/there/out/dist/dashpay-desktop-${tag#v}-windows-x64-setup.exe" \
      --leaf-hash "$(jq -r .windows_leaf_sha256 docs/release/signing-identities.json | tr '[:upper:]' '[:lower:]')"
}
named() {
  echo "Windows signature: $1"
  trap - EXIT
  rm -rf "$work"
  exit 0
}

there=0
valid_there || there=$?
((there != 2)) || die "cannot read detached-sigs/$tag; run this again"
if ((there == 0)); then
  echo "windows-signature: detached-sigs/$tag holds a valid signature of this build already"
  named "$tip"
fi
[[ -z "$tip" ]] || ((again)) || die "detached-sigs/$tag holds a signature that does not pass for this build (above). To sign anew: --again"

ci/release/sign-windows.sh --version "${tag#v}" --unsigned-dir "$work/unsigned" --sigs-dir "$work/sigs" --out-dir "$work/out" \
  --pkcs11-module "$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib" \
  --pkcs11-cert "pkcs11:id=%01;object=X.509%20Certificate%20for%20PIV%20Authentication;type=cert" --pkcs11-key "pkcs11:id=%01;type=private" \
  --chain docs/release/windows-chain.pem --tsa http://timestamp.digicert.com

# From here on the signature exists, and nothing but a push ends with it thrown away.
# shellcheck disable=SC2329 # the trap calls it
kept() {
  echo "windows-signature: the installer is signed, but its signature is not on detached-sigs/$tag. Do not sign again; push what is kept, from this checkout:
  ci/release/push-detached-sigs.sh --tag $tag --sigs-dir '$work/sigs'
Then delete $work" >&2
}
trap kept EXIT
before=$tip
for n in 1 2 3 4; do
  # An attempt can have arrived although it failed, and a second person can have been faster.
  if valid_there && [[ "$tip" != "$before" ]]; then named "$tip"; fi
  ((n < 4)) || break
  if pushed=$(ci/release/push-detached-sigs.sh --tag "$tag" --sigs-dir "$work/sigs"); then named "$pushed"; fi
  sleep "$((n * ${DW_RETRY_SECONDS:-10}))"
done
die "the push failed three times"
