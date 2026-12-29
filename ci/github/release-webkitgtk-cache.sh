#!/usr/bin/env bash
# GitHub Actions (release.yml, `webkitgtk` job): reuse a verified WebKitGTK build artifact from a prior
# release.yml run on origin/main whose pinned inputs match HEAD byte-for-byte.
#
#   ci/github/release-webkitgtk-cache.sh restore KEY OUT.tar
#
# Exits 0 and writes OUT.tar on a verified hit; exits 1 on any miss, provenance mismatch or API error
# so the caller falls back cleanly to building WebKitGTK from source. No Actions cache is used.
#
# Needs: gh, jq, git, python3, GH_TOKEN, GH_REPO, GITHUB_RUN_ID.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
usage="usage: release-webkitgtk-cache.sh restore KEY OUT.tar"

[[ "${1:-}" == restore ]] || { echo "$usage" >&2; exit 2; }
key=${2:?$usage}
out_tar=${3:?$usage}

repo=${GH_REPO:?}
self=${GITHUB_RUN_ID:?}
[[ "$key" =~ ^webkitgtk-jammy-[0-9]+\.[0-9]+\.[0-9]+-[0-9a-f]{16}$ ]] || {
  echo "::warning::webkitgtk-cache: unexpected cache key '$key'; building from source" >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pinned_files=(
  ci/github/webkitgtk.pin
  ci/github/webkitgtk-build.sh
  ci/github/webkitgtk-gcc12-angle.patch
)

if [[ -z "${DW_WEBKIT_CACHE_NO_FETCH:-}" ]]; then
  if ! git fetch --quiet --no-tags origin '+refs/heads/main:refs/remotes/origin/main'; then
    echo "::warning::webkitgtk-cache: cannot fetch origin/main; building from source" >&2
    exit 1
  fi
fi

if [[ "$(git rev-parse --is-shallow-repository)" != false ]]; then
  echo "::warning::webkitgtk-cache: shallow checkout; cannot verify ancestry; building from source" >&2
  exit 1
fi

declare -A want_blob=()
for f in "${pinned_files[@]}"; do
  want_blob[$f]=$(git rev-parse "HEAD:$f") || {
    echo "::warning::webkitgtk-cache: cannot resolve HEAD:$f; building from source" >&2
    exit 1
  }
done

if ! artifacts_json=$(gh api "repos/$repo/actions/artifacts?name=$key&per_page=100"); then
  echo "::warning::webkitgtk-cache: cannot list artifacts for $key; building from source" >&2
  exit 1
fi

candidates=$(jq -r --arg self "$self" --arg name "$key" '
  [.artifacts[]
   | select(.name == $name
            and .expired == false
            and .workflow_run != null
            and (.workflow_run.id | tostring) != $self
            and .workflow_run.repository_id == .workflow_run.head_repository_id)]
  | sort_by(.created_at) | reverse | .[:5]
  | .[] | "\(.id) \(.workflow_run.id) \(.workflow_run.head_sha)"
' <<<"$artifacts_json")

if [[ -z "$candidates" ]]; then
  echo "webkitgtk-cache: miss (no unexpired artifact named $key)"
  exit 1
fi

verify_candidate() {
  local art_id=$1 run_id=$2 head_sha=$3
  local run_json path full_name event branch jobs_ok job noted cdir zip_path expected_sha actual_sha got_key f have_blob

  if ! run_json=$(gh api "repos/$repo/actions/runs/$run_id"); then
    echo "webkitgtk-cache: skipping artifact $art_id (cannot read run $run_id)" >&2
    return 1
  fi
  IFS=$'\t' read -r path full_name event branch < <(
    jq -r '[.path // "", .repository.full_name // "", .event // "", .head_branch // ""] | @tsv' <<<"$run_json"
  )
  if [[ "$path" != ".github/workflows/release.yml" || "$full_name" != "$repo" ]]; then
    echo "webkitgtk-cache: skipping artifact $art_id (run $run_id is $path in $full_name, not release.yml in $repo)" >&2
    return 1
  fi
  case "$event" in
    push)
      [[ "$branch" =~ ^v ]] || { echo "webkitgtk-cache: skipping artifact $art_id (push ref '$branch' is not a v* tag)" >&2; return 1; }
      ;;
    schedule | workflow_dispatch)
      [[ "$branch" == main ]] || { echo "webkitgtk-cache: skipping artifact $art_id ($event branch '$branch' is not main)" >&2; return 1; }
      ;;
    *)
      echo "webkitgtk-cache: skipping artifact $art_id (disallowed event '$event')" >&2
      return 1
      ;;
  esac

  if ! git merge-base --is-ancestor "$head_sha" refs/remotes/origin/main 2>/dev/null; then
    echo "webkitgtk-cache: skipping artifact $art_id ($head_sha is not an ancestor of origin/main)" >&2
    return 1
  fi
  for f in "${pinned_files[@]}"; do
    have_blob=$(git rev-parse "$head_sha:$f" 2>/dev/null) || {
      echo "webkitgtk-cache: skipping artifact $art_id ($head_sha lacks $f)" >&2
      return 1
    }
    if [[ "$have_blob" != "${want_blob[$f]}" ]]; then
      echo "webkitgtk-cache: skipping artifact $art_id ($f at $head_sha differs from HEAD)" >&2
      return 1
    fi
  done

  if ! jobs_ok=$(gh api --paginate "repos/$repo/actions/runs/$run_id/jobs?filter=all&per_page=100" \
    --jq '.jobs[] | select(.name == "WebKitGTK (pinned, Ubuntu 22.04)" and .status == "completed" and .conclusion == "success") | .id'); then
    echo "webkitgtk-cache: skipping artifact $art_id (cannot read jobs of run $run_id)" >&2
    return 1
  fi
  if [[ -z "$jobs_ok" ]]; then
    echo "webkitgtk-cache: skipping artifact $art_id (webkitgtk job in run $run_id did not succeed)" >&2
    return 1
  fi
  # Any job of the run could have uploaded the artifact. Only the webkitgtk job can annotate itself.
  noted=
  for job in $jobs_ok; do
    noted+=$(gh api "repos/$repo/check-runs/$job/annotations?per_page=100" \
      --jq '.[] | select(.title == "webkitgtk-source-build") | .message')$'\n' || {
      echo "webkitgtk-cache: skipping artifact $art_id (cannot read what job $job noted)" >&2
      return 1
    }
  done

  cdir="$work/cand-$art_id"
  mkdir -p "$cdir"
  zip_path="$cdir/artifact.zip"
  if ! gh api "repos/$repo/actions/artifacts/$art_id/zip" > "$zip_path"; then
    echo "webkitgtk-cache: skipping artifact $art_id (download failed)" >&2
    return 1
  fi

  if ! python3 -I - "$zip_path" "$cdir/extracted" <<'PY'; then
import pathlib, sys, zipfile

allowed = {"webkitgtk-jammy.tar", "webkitgtk-jammy.tar.sha256", "webkitgtk-jammy.key"}
dest = pathlib.Path(sys.argv[2])
dest.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(sys.argv[1], "r") as zf:
    names = [i.filename for i in zf.infolist() if not i.is_dir()]
    if set(names) != allowed:
        sys.exit(f"unexpected zip entries: {sorted(names)}")
    for info in zf.infolist():
        if info.is_dir():
            continue
        if "/" in info.filename or "\\" in info.filename or info.filename not in allowed:
            sys.exit(f"unsafe zip entry: {info.filename}")
        with zf.open(info, "r") as src, open(dest / info.filename, "wb") as dst:
            while True:
                chunk = src.read(1024 * 1024)
                if not chunk:
                    break
                dst.write(chunk)
PY
    echo "webkitgtk-cache: skipping artifact $art_id (invalid zip contents)" >&2
    return 1
  fi

  got_key=$(tr -d '\r\n' < "$cdir/extracted/webkitgtk-jammy.key")
  if [[ "$got_key" != "$key" ]]; then
    echo "webkitgtk-cache: skipping artifact $art_id (embedded key '$got_key' != '$key')" >&2
    return 1
  fi

  expected_sha=$(awk '{print $1}' "$cdir/extracted/webkitgtk-jammy.tar.sha256" | head -n 1)
  if [[ ! "$expected_sha" =~ ^[0-9a-f]{64}$ ]]; then
    echo "webkitgtk-cache: skipping artifact $art_id (malformed tar sha256)" >&2
    return 1
  fi
  actual_sha=$(python3 -I -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' \
    "$cdir/extracted/webkitgtk-jammy.tar")
  if [[ "$actual_sha" != "$expected_sha" ]]; then
    echo "webkitgtk-cache: skipping artifact $art_id (tar sha256 $actual_sha != $expected_sha)" >&2
    return 1
  fi

  if ! grep -qxF "$key $actual_sha" <<<"$noted"; then
    echo "webkitgtk-cache: skipping artifact $art_id (no webkitgtk job of run $run_id noted building $actual_sha)" >&2
    return 1
  fi

  if ! "$here/webkitgtk-build.sh" verify-tar "$cdir/extracted/webkitgtk-jammy.tar"; then
    echo "webkitgtk-cache: skipping artifact $art_id (verify-tar failed)" >&2
    return 1
  fi

  mkdir -p "$(dirname "$out_tar")" && mv "$cdir/extracted/webkitgtk-jammy.tar" "$out_tar" || return 1
  echo "webkitgtk-cache: hit $key from release.yml run $run_id (artifact $art_id, commit ${head_sha:0:12}, sha256 $actual_sha)"
  return 0
}

while read -r art_id run_id head_sha; do
  [[ -n "$art_id" ]] || continue
  if verify_candidate "$art_id" "$run_id" "$head_sha"; then
    exit 0
  fi
done <<<"$candidates"

echo "webkitgtk-cache: miss (no candidate artifact for $key passed verification)"
exit 1
