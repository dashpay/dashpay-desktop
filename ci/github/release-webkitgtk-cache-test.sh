#!/usr/bin/env bash
# Tests ci/github/release-webkitgtk-cache.sh against a fake gh and a throwaway git repository. No network.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

repo=$work/repo
mkdir -p "$repo/ci/github" "$work/bin" "$work/api"
cp "$here/release-webkitgtk-cache.sh" "$repo/ci/github/"
cp "$here/webkitgtk.pin" "$repo/ci/github/"
cp "$here/webkitgtk-gcc12-angle.patch" "$repo/ci/github/"
cat > "$repo/ci/github/webkitgtk-build.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
  verify-tar)
    [[ -z "${FAKE_VERIFY_FAILS:-}" ]] || exit 1
    [[ -f "${2:-}" ]]
    ;;
  *) exit 2 ;;
esac
EOF
chmod +x "$repo/ci/github/release-webkitgtk-cache.sh" "$repo/ci/github/webkitgtk-build.sh"

export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
git -C "$repo" init -q -b main
git -C "$repo" config commit.gpgsign false
git -C "$repo" add ci/github
git -C "$repo" commit -q -m "base"
base_sha=$(git -C "$repo" rev-parse HEAD)

# Another commit on main that does NOT change WebKitGTK inputs.
echo "unrelated" > "$repo/README.md"
git -C "$repo" add README.md
git -C "$repo" commit -q -m "unrelated"
main_sha=$(git -C "$repo" rev-parse HEAD)
git -C "$repo" update-ref refs/remotes/origin/main "$main_sha"

# A commit on main whose webkitgtk.pin differs from HEAD.
git -C "$repo" checkout -q -b altered "$base_sha"
printf '# altered\n' >> "$repo/ci/github/webkitgtk.pin"
git -C "$repo" commit -q -am "altered pin"
altered_sha=$(git -C "$repo" rev-parse HEAD)

# An unmerged branch commit (not an ancestor of origin/main) with matching inputs.
git -C "$repo" checkout -q -b off-main "$base_sha"
echo "side" > "$repo/SIDE.md"
git -C "$repo" add SIDE.md
git -C "$repo" commit -q -m "off-main"
off_main_sha=$(git -C "$repo" rev-parse HEAD)

git -C "$repo" checkout -q main

key="webkitgtk-jammy-2.54.5-0123456789abcdef"

make_zip() {
  local out_zip=$1 payload=$2 embedded_key=$3 override_sha=${4:-} extra_file=${5:-}
  python3 -I - "$out_zip" "$payload" "$embedded_key" "$override_sha" "$extra_file" <<'PY'
import hashlib, sys, zipfile

out_zip, payload, embedded_key, override_sha, extra_file = sys.argv[1:6]
data = payload.encode("utf-8")
sha = override_sha or hashlib.sha256(data).hexdigest()
with zipfile.ZipFile(out_zip, "w") as zf:
    zf.writestr("webkitgtk-jammy.tar", data)
    zf.writestr("webkitgtk-jammy.tar.sha256", f"{sha}  webkitgtk-jammy.tar\n")
    zf.writestr("webkitgtk-jammy.key", f"{embedded_key}\n")
    if extra_file:
        zf.writestr(extra_file, b"extra")
PY
}

make_zip "$work/good.zip" "fake-tar-bytes" "$key"
make_zip "$work/other-tar.zip" "planted-tar-bytes" "$key"
good_sha=$(python3 -I -c 'import hashlib; print(hashlib.sha256(b"fake-tar-bytes").hexdigest())')
make_zip "$work/bad-sha.zip" "fake-tar-bytes" "$key" "0000000000000000000000000000000000000000000000000000000000000000"
make_zip "$work/bad-key.zip" "fake-tar-bytes" "webkitgtk-jammy-2.54.5-fedcba9876543210"
make_zip "$work/extra.zip" "fake-tar-bytes" "$key" "" "stray.txt"

cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == api ]] || exit 4
shift
paginate=0
if [[ ${1:-} == --paginate ]]; then paginate=1; shift; fi
path=$1; shift
jq_filter=
while [[ $# -gt 0 ]]; do
  case $1 in
    --jq) jq_filter=$2; shift 2 ;;
    *) shift ;;
  esac
done
case "$path" in
  repos/*/actions/artifacts\?*)
    [[ -f "$API/artifacts.json" ]] || exit 1
    body=$(cat "$API/artifacts.json")
    ;;
  repos/*/actions/artifacts/*/zip)
    id=${path#repos/*/actions/artifacts/}
    id=${id%/zip}
    [[ -f "$API/zip-$id" ]] || exit 1
    cat "$API/zip-$id"
    exit 0
    ;;
  repos/*/actions/runs/*/jobs*)
    id=${path#repos/*/actions/runs/}
    id=${id%/jobs*}
    [[ -f "$API/jobs-$id.json" ]] || exit 1
    body=$(cat "$API/jobs-$id.json")
    ;;
  repos/*/check-runs/*/annotations*)
    id=${path#repos/*/check-runs/}
    id=${id%/annotations*}
    [[ -f "$API/notes-$id.json" ]] || exit 1
    body=$(cat "$API/notes-$id.json")
    ;;
  repos/*/actions/runs/*)
    id=${path#repos/*/actions/runs/}
    [[ -f "$API/run-$id.json" ]] || exit 1
    body=$(cat "$API/run-$id.json")
    ;;
  *) exit 4 ;;
esac
if [[ -n "$jq_filter" ]]; then
  jq -r "$jq_filter" <<<"$body"
else
  printf '%s\n' "$body"
fi
GH
chmod +x "$work/bin/gh"

reset_api() { rm -rf "$work/api"; mkdir -p "$work/api"; echo '{"artifacts":[]}' > "$work/api/artifacts.json"; }
add_candidate() {
  # add_candidate ART_ID RUN_ID HEAD_SHA CREATED PATH EVENT BRANCH JOB_CONCL ZIP_FILE [REPO_ID] [HEAD_REPO_ID] [EXPIRED]
  local art=$1 run=$2 sha=$3 created=$4 wfpath=$5 event=$6 branch=$7 concl=$8 zipf=$9
  local rid=${10:-1} hrid=${11:-1} exp=${12:-false}
  jq --argjson id "$art" --arg name "$key" --argjson exp "$exp" --arg c "$created" \
     --argjson run "$run" --arg sha "$sha" --argjson rid "$rid" --argjson hrid "$hrid" \
     '.artifacts += [{id:$id, name:$name, expired:$exp, created_at:$c, workflow_run:{id:$run, head_sha:$sha, repository_id:$rid, head_repository_id:$hrid}}]' \
     "$work/api/artifacts.json" > "$work/api/a.tmp" && mv "$work/api/a.tmp" "$work/api/artifacts.json"
  jq -n --arg p "$wfpath" --arg r "dashpay/dashpay-desktop" --arg e "$event" --arg b "$branch" \
    '{path:$p, repository:{full_name:$r}, event:$e, head_branch:$b}' > "$work/api/run-$run.json"
  jq -n --arg m "$key $good_sha" '[{title:"webkitgtk-source-build", message:$m}]' > "$work/api/notes-$run.json"
  jq -n --arg c "$concl" --argjson id "$run" \
    '{jobs:[{id:$id, name:"WebKitGTK (pinned, Ubuntu 22.04)", status:"completed", conclusion:$c}]}' > "$work/api/jobs-$run.json"
  cp "$zipf" "$work/api/zip-$art"
}

run_restore() {
  local out=$work/out.tar
  rm -f "$out"
  if (cd "$repo" && PATH="$work/bin:$PATH" API="$work/api" GH_TOKEN=t GH_REPO=dashpay/dashpay-desktop \
      GITHUB_RUN_ID=999 DW_WEBKIT_CACHE_NO_FETCH=1 \
      ./ci/github/release-webkitgtk-cache.sh restore "$key" "$out") > "$work/log" 2>&1; then
    echo hit
  else
    echo miss
  fi
}

expect() {
  local name=$1 want=$2 got
  got=$(run_restore)
  if [[ "$got" == "$want" ]]; then
    echo "ok: $name"
  else
    echo "FAIL: $name: expected $want, got $got"
    cat "$work/log"
    fail=1
  fi
}

reset_api
add_candidate 10 100 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
expect "verified release.yml tag push artifact hits" hit
[[ "$(cat "$work/out.tar")" == "fake-tar-bytes" ]] || { echo "FAIL: restored bytes differ"; fail=1; }

reset_api
add_candidate 11 101 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "schedule" "main" "success" "$work/good.zip"
expect "verified release.yml main schedule artifact hits" hit

reset_api
add_candidate 12 102 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/ci.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
expect "artifact from ci.yml is rejected" miss

reset_api
add_candidate 13 103 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "pull_request" "feat/x" "success" "$work/good.zip"
expect "artifact from pull_request event is rejected" miss

reset_api
add_candidate 14 104 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "workflow_dispatch" "feat/x" "success" "$work/good.zip"
expect "artifact from feature-branch dispatch is rejected" miss

reset_api
add_candidate 15 105 "$off_main_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.9" "success" "$work/good.zip"
expect "artifact from commit outside origin/main is rejected" miss

# Even if altered_sha were on origin/main, differing webkitgtk.pin blob is rejected.
git -C "$repo" update-ref refs/remotes/origin/main "$altered_sha"
reset_api
add_candidate 16 106 "$altered_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
expect "artifact whose commit had a different webkitgtk.pin is rejected" miss
git -C "$repo" update-ref refs/remotes/origin/main "$main_sha"

reset_api
add_candidate 17 107 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "failure" "$work/good.zip"
expect "artifact from failed webkitgtk job is rejected" miss

reset_api
add_candidate 26 115 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "failure" "$work/good.zip"
cat "$work/api/jobs-115.json" "$work/api/jobs-115.json" > "$work/api/j.tmp" && mv "$work/api/j.tmp" "$work/api/jobs-115.json"
expect "a failed webkitgtk job is rejected when the jobs span two pages" miss

reset_api
add_candidate 27 116 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/other-tar.zip"
expect "a consistent artifact with a tar the webkitgtk job did not note is rejected" miss

reset_api
add_candidate 28 117 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
echo '[]' > "$work/api/notes-117.json"
expect "an artifact from a run that reused a build is rejected" miss
rm "$work/api/notes-117.json"
expect "an artifact whose job's notes cannot be read is rejected" miss

reset_api
add_candidate 18 108 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/bad-sha.zip"
expect "artifact with mismatched tar sha256 is rejected" miss

reset_api
add_candidate 19 109 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/bad-key.zip"
expect "artifact with mismatched embedded key is rejected" miss

reset_api
add_candidate 20 110 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/extra.zip"
expect "artifact with unexpected extra zip file is rejected" miss

reset_api
add_candidate 21 111 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip" 1 2
expect "artifact from fork repository_id is rejected" miss

reset_api
add_candidate 22 999 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
expect "artifact from current run is ignored" miss

reset_api
add_candidate 23 112 "$base_sha" "2026-12-23T04:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.2" "success" "$work/bad-sha.zip"
add_candidate 24 113 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
expect "falls back to next valid candidate when newest fails verification" hit

reset_api
add_candidate 25 114 "$base_sha" "2026-12-23T03:00:00Z" ".github/workflows/release.yml" "push" "v1.0.1-rc.1" "success" "$work/good.zip"
FAKE_VERIFY_FAILS=1 expect "verify-tar failure rejects artifact" miss

reset_api
rm -f "$work/api/artifacts.json"
expect "API failure fails open to cache miss" miss

# A renamed job or note in release.yml would quietly turn every run into a miss.
for line in '    name: WebKitGTK (pinned, Ubuntu 22.04)' '          echo "::notice title=webkitgtk-source-build::$KEY $sha"'; do
  grep -qxF -- "$line" "$here/../../.github/workflows/release.yml" || { echo "FAIL: release.yml has no line: $line"; fail=1; }
done

[[ $fail == 0 ]] && echo "release-webkitgtk-cache-test: ok"
exit "$fail"
