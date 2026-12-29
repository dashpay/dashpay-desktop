#!/usr/bin/env bash
# Store a release's detached signatures in this repository, on the branch detached-sigs/<tag>
# (docs/release/SIGNING.md). Each commit holds only <tag>/, a copy of --sigs-dir: detached signatures only, no
# binary and no key. A new branch starts with a commit that has no parent and no .github/, so pushing it starts no
# workflow. Signing again for the same tag adds a commit on top of the existing tip; the push is never forced. Who
# may create or move these branches is the repository ruleset's job (docs/release/STABLE-SIGNING.md).
#
#   ci/release/push-detached-sigs.sh --tag <vX.Y.Z[-rc.N]> --sigs-dir <dir> [--remote origin] [--gpg-key <fpr>]
#
# Run it from a checkout of this repository; --remote is that checkout's remote for this repository.
# --gpg-key signs the commit with that key (git commit-tree signs nothing otherwise). Stdout is only the commit's
# full hash: release-publish-signed.yml's sigs_ref, or release-sign.yml's windows_sig_ref.
set -euo pipefail

tag=
sigs_dir=
remote=origin
gpg_key=

while (($#)); do
  case "$1" in
    --tag) tag=${2:?}; shift 2 ;;
    --sigs-dir) sigs_dir=${2:?}; shift 2 ;;
    --remote) remote=${2:?}; shift 2 ;;
    --gpg-key) gpg_key=${2:?}; shift 2 ;;
    *) echo "push-detached-sigs: unknown option: $1" >&2; exit 1 ;;
  esac
done

die() { echo "push-detached-sigs: $*" >&2; exit 1; }

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "--tag must be vX.Y.Z or vX.Y.Z-rc.N"
[[ -d "$sigs_dir" && ! -L "$sigs_dir" ]] || die "--sigs-dir is not a directory: ${sigs_dir:-<unset>}"
[[ -s "$sigs_dir/unsigned.SHA256SUMS" ]] || die "$sigs_dir has no unsigned.SHA256SUMS (run ci/release/fetch-unsigned.sh first)"

sigs_dir=$(cd "$sigs_dir" && pwd)
version=${tag#v}
branch="detached-sigs/$tag"
max_size=1048576
max_cs_size=16777216
repo_root=$(git rev-parse --show-toplevel) || die "run this from a checkout of this repository"
g() { git -C "$repo_root" "$@"; }

[[ -z "$(find "$sigs_dir" -mindepth 1 ! -type f ! -type d -print -quit)" ]] ||
  die "$sigs_dir holds something that is neither a file nor a directory (a link?)"

files=()
while IFS= read -r -d '' f; do
  rel=${f#"$sigs_dir"/}
  case "$rel" in
    unsigned.SHA256SUMS | SHA256SUMS | SHA256SUMS.asc) ;;
    stable/stable-update.json | stable/stable-update.json.asc) ;;
    win/*-"$version-windows-x64-setup.exe.pem") ;;
    osx/*/manifest.json | osx/*/Contents/_CodeSignature/CodeResources | osx/*/Contents/CodeResources) ;;
    osx/*.cs) ;;
    *) die "unexpected file $rel in $sigs_dir: only detached signatures belong on $branch" ;;
  esac
  limit=$max_size
  [[ "$rel" != osx/*.cs ]] || limit=$max_cs_size
  size=$(wc -c < "$f" | tr -d ' ')
  ((size > 0 && size <= limit)) || die "$rel is empty or larger than $limit bytes"
  ! LC_ALL=C grep -qE 'PRIVATE KEY|SECRET KEY|secret key' "$f" || die "$rel looks like it holds a private key; refusing to push it"
  files+=("$rel")
done < <(find "$sigs_dir" -type f -print0 | LC_ALL=C sort -z)

url=$(g remote get-url "$remote") || die "no git remote '$remote' in $repo_root"
parent=
rc=0
g ls-remote --exit-code --heads "$remote" "refs/heads/$branch" >/dev/null || rc=$?
case $rc in
  0)
    g fetch --quiet "$remote" "+refs/heads/$branch:refs/remotes/$remote/$branch"
    parent=$(g rev-parse --verify "refs/remotes/$remote/$branch^{commit}")
    ;;
  2) ;;
  *) die "could not list $branch on $url (git ls-remote exit $rc)" ;;
esac

index=$(mktemp -d)
trap 'rm -rf "$index"' EXIT
for rel in "${files[@]}"; do
  oid=$(g hash-object -w --no-filters -- "$sigs_dir/$rel")
  GIT_INDEX_FILE="$index/index" g update-index --add --cacheinfo "100644,$oid,$tag/$rel"
done
tree=$(GIT_INDEX_FILE="$index/index" g write-tree)

if [[ -n "$parent" && "$(g rev-parse "$parent^{tree}")" == "$tree" ]]; then
  echo "push-detached-sigs: $branch in $url already holds exactly these ${#files[@]} files" >&2
  echo "$parent"
  exit 0
fi

commit_args=("$tree" -m "Detached signatures for DashPay Desktop $tag")
[[ -z "$parent" ]] || commit_args+=(-p "$parent")
[[ -z "$gpg_key" ]] || commit_args+=("-S$gpg_key")
commit=$(g commit-tree "${commit_args[@]}")
g push --quiet "$remote" "$commit:refs/heads/$branch"
echo "push-detached-sigs: pushed ${#files[@]} files to $branch in $url" >&2
echo "$commit"
