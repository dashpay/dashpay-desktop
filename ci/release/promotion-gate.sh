#!/usr/bin/env bash
# May a published stable pre-release become the Latest release, which installed copies update to? Anybody can run this: it
# only reads, and it fails closed (docs/release/STABLE-SIGNING.md). promote.sh runs it and does nothing unless it passes.
#
#   ci/release/promotion-gate.sh --tag vX.Y.Z --repo owner/name [--plan-result URL] [--record FILE]
#
# Run it from a full-history checkout of main. It requires that:
#   1. the release is published as an immutable pre-release with exactly the files of a stable release, each with the checksum that
#      its SHA256SUMS lists, and its page still says that it is under test. One that was taken back never passes. The
#      workflow published it and attested the update manifest and the signatures, after it had verified them;
#   2. the version is newer than Latest, and its commit is on main;
#   3. ci.yml and nightly.yml are green on the commit (gate-lib.sh);
#   4. the installed-app tests on macOS, Windows and Linux are green for exactly these files: for each, the newest run on
#      main whose title names the tag and the SHA-256 of its SHA256SUMS. GitHub sets the title from the run's inputs, and
#      the run fails when the release's SHA256SUMS has another checksum, so no run of other files counts;
#   5. no open issue is labelled release-blocker or release-hold.
#
#   6. if a stored format of the wallet changed (stored-formats.sh) since Latest, or since a version that was taken back after
#      Latest, the update of existing wallets was tested by the plan in docs/release/CHECKLIST.md, section 7: copies of those
#      versions stay installed and update to this one. --plan-result is the issue or comment in this repository with the
#      result, by an account that can write here. For each such version it has the line
#          Test plan passed: vOLD to vX.Y.Z, SHA256SUMS <the SHA-256 of the release's SHA256SUMS>
#
# It asks for no waiting time. --record writes the answer with the runs it relied on, as Markdown for the release page.
set -euo pipefail

tag=
repo=
record=
plan=
while (($#)); do
  case "$1" in
    --tag) tag=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    --record) record=${2:?}; shift 2 ;;
    --plan-result) plan=${2:?}; shift 2 ;;
    *) echo "promotion-gate: unknown option: $1" >&2; exit 1 ;;
  esac
done
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "::error::promotion-gate: $*" >&2; exit 1; }
# shellcheck source=ci/release/gate-lib.sh
source "$here/gate-lib.sh"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--tag must be a stable vX.Y.Z (got '$tag')"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
version=${tag#v}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
[[ -z "$record" || "$record" == /* ]] || record=$PWD/$record
cd "$here/../.."

require_newer "$tag"
git fetch --quiet origin '+refs/heads/main:refs/remotes/origin/main' "+refs/tags/$tag:refs/tags/$tag" \
  ${latest:+"+refs/tags/$latest:refs/tags/$latest"} || die "cannot fetch main and the tags $tag ${latest:-}"
sha=$(git rev-parse --verify "refs/tags/$tag^{commit}")
git merge-base --is-ancestor "$sha" refs/remotes/origin/main || die "$tag ($sha) is not on main"

gh api "repos/$repo/releases/tags/$tag" > "$work/release.json" || die "$tag has no published release"
jq -e --arg t "$tag" '.tag_name == $t and .prerelease == true and .draft == false' "$work/release.json" > /dev/null ||
  die "the release $tag is not a published pre-release"
[[ "$(jq -r .author.login "$work/release.json")" == "github-actions[bot]" ]] || die "the release $tag was not published by the workflow"
[[ "$(jq .immutable "$work/release.json")" == true ]] || die "the release $tag is not immutable: its files could have been replaced"
state=$(state_of < "$work/release.json") || die "cannot tell what the page of $tag says"
[[ "$state" == under-test ]] || die "the page of $tag is '$state', not that of a version under test"

# Its files: GitHub's own checksum of each asset against the release's SHA256SUMS.
jq -r '.assets[] | select(.state == "uploaded") | "\(.digest // "none")  \(.name)"' "$work/release.json" | LC_ALL=C sort -k2 > "$work/have"
prefix=dashpay-desktop-$version
listed=("$prefix-linux-amd64.deb" "$prefix-linux-x86_64.AppImage" "$prefix-linux-x86_64.flatpak" "$prefix-macos-universal.app.tar.gz"
  "$prefix-macos-universal.dmg" "$prefix-sbom-npm.cdx.json" "$prefix-sbom-rust.cdx.json" "$prefix-windows-x64-setup.exe")
printf '%s\n' SHA256SUMS SHA256SUMS.asc stable-update.json stable-update.json.asc "${listed[@]}" | LC_ALL=C sort |
  cmp -s - <(awk '{print $2}' "$work/have") || die "$tag does not have exactly the 12 files of a stable release"
sums=$(awk '$2 == "SHA256SUMS" {print $1}' "$work/have")
[[ "$sums" =~ ^sha256:[0-9a-f]{64}$ ]] || die "GitHub names no checksum for SHA256SUMS"
sums=${sums#sha256:}
id=$(jq -r '.assets[] | select(.name == "SHA256SUMS") | .id' "$work/release.json")
gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$id" > "$work/SHA256SUMS" || die "cannot download SHA256SUMS"
[[ "$(python3 -I -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$work/SHA256SUMS")" == "$sums" ]] ||
  die "the downloaded SHA256SUMS is not the one GitHub describes"
cmp -s <(LC_ALL=C sort -k2 "$work/SHA256SUMS" | awk '{print "sha256:" $1, $2}') \
  <(awk '$2 !~ /^(SHA256SUMS|stable-update\.json)(\.asc)?$/ {print $1, $2}' "$work/have") ||
  die "a file of $tag has another checksum than its SHA256SUMS lists"

# SHA256SUMS does not cover itself, the update manifest and the two signatures. The publishing workflow verified them
# against the pinned keys and then attested them: the published ones must be those.
mkdir "$work/attested"
for f in SHA256SUMS SHA256SUMS.asc stable-update.json stable-update.json.asc; do
  id=$(jq -r --arg n "$f" '.assets[] | select(.name == $n) | .id' "$work/release.json")
  gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$id" > "$work/attested/$f" || die "cannot download $f"
  gh attestation verify "$work/attested/$f" --repo "$repo" --signer-workflow "$repo/.github/workflows/release-publish-signed.yml" \
    --source-ref "refs/tags/$tag" --source-digest "$sha" > /dev/null || die "$f has no attestation from release-publish-signed.yml at $tag: it is not what the workflow verified"
done

require_no_hold
require_green "$sha" "$tag"

apps=()
app_test() { # app_test WORKFLOW TITLE COMMAND
  local want="$2 of $tag, SHA256SUMS $sums" run status conclusion rid head
  run=$(gh api "repos/$repo/actions/workflows/$1/runs?event=workflow_dispatch&branch=main&per_page=100" \
    --jq "[.workflow_runs[] | select(.display_title == \"$want\")] | sort_by(.created_at, .id) | last // empty | \"\(.status) \(.conclusion) \(.id) \(.head_sha)\"") ||
    die "cannot list the runs of $1"
  read -r status conclusion rid head <<< "${run:-none none none none}"
  [[ "$status $conclusion" == "completed success" ]] ||
    die "$2: no green run for these files (newest: $status $conclusion $rid); run it with: $3 -f tag=$tag -f sha=$sha -f sums=$sums"
  git merge-base --is-ancestor "$head" refs/remotes/origin/main || die "$2: run $rid did not run on a commit of main"
  apps+=("$2|$rid")
}
for test in "${app_tests[@]}"; do
  IFS='|' read -r workflow name _ <<< "$test"
  app_test "$workflow" "$name" "gh workflow run $workflow --ref main"
done

age=$(jq '((now - (.published_at | fromdate)) / 3600) | floor' "$work/release.json")
taken_back_since "$latest" "$tag"
compared=
formats=
plan_lines=()
for old in $latest $back; do
  git fetch --quiet origin "+refs/tags/$old:refs/tags/$old" || die "cannot fetch the tag $old"
  changed=$("$here/stored-formats.sh" changed "refs/tags/$old" "$sha") || die "cannot compare the stored formats of $old and $tag"
  compared+="${compared:+, }$old$([[ "$old" == "$latest" ]] || echo " (taken back)")"
  [[ -n "$changed" ]] || continue
  plan_lines+=("Test plan passed: $old to $tag, SHA256SUMS $sums")
  formats+="${formats:+; }since $old: $(paste -sd ';' - <<< "$changed" | sed 's/;/; /g')"
done
if [[ -z "$compared" ]]; then formats="nothing to compare with"; else formats="${formats:-no} (compared with $compared)"; fi

plan_result="not needed"
if ((${#plan_lines[@]})); then
  need="a stored format of the wallet changed ($formats), so the plan in docs/release/CHECKLIST.md, section 7, comes first"
  [[ -n "$plan" ]] || die "$need. When every step has passed, write the result in an issue or a comment of this repository, with
$(printf '  %s\n' "${plan_lines[@]}")
and name its address: --plan-result URL"
  case "$plan" in
    "https://github.com/$repo/"*) at=${plan#"https://github.com/$repo/"} ;;
    *) at= ;;
  esac
  if [[ "$at" =~ ^(issues|pull)/[0-9]+#issuecomment-([0-9]+)$ ]]; then
    at=issues/comments/${BASH_REMATCH[2]}
  elif [[ ! "$at" =~ ^issues/[0-9]+$ ]]; then
    die "--plan-result must be the address of an issue or a comment in $repo"
  fi
  gh api "repos/$repo/$at" > "$work/plan.json" || die "cannot read --plan-result $plan"
  author=$(jq -r '.user.login // ""' "$work/plan.json")
  [[ "$author" =~ ^[A-Za-z0-9_-]+(\[bot\])?$ ]] || die "cannot tell who wrote --plan-result $plan"
  may=$(gh api "repos/$repo/collaborators/$author/permission" --jq .permission) || die "cannot tell whether $author, who wrote --plan-result, can write here"
  [[ "$may" == admin || "$may" == write ]] || die "$author, who wrote --plan-result, cannot write to $repo: anybody can comment, so that does not count"
  jq -r '.body // ""' "$work/plan.json" | tr -d '\r' > "$work/plan.txt"
  for line in "${plan_lines[@]}"; do
    grep -qxF -- "$line" "$work/plan.txt" || die "$need. --plan-result does not have this line: $line"
  done
  plan_result="[passed]($plan)"
fi

echo "promotion-gate: $tag ($sha) may become Latest: CI $ci_run, Nightly $nightly_run, app tests ${apps[*]##*|}, out for $age h, stored formats changed: $formats"
if [[ -n "$record" ]]; then
  run_link() { echo "[$1](https://github.com/$repo/actions/runs/$1)"; }
  {
    echo "<!-- promotion-record -->"
    echo "<details><summary>Why this version was released</summary>"
    echo
    echo "It was published as a pre-release first, and became the latest release when these checks had passed for exactly the files on"
    echo "this page (\`ci/release/promotion-gate.sh\`, $(date -u +%Y-%m-%dT%H:%MZ))."
    echo
    echo "| Check | Result |"
    echo "|---|---|"
    echo "| Commit | \`$sha\` |"
    echo "| SHA-256 of SHA256SUMS | \`$sums\` |"
    echo "| Full CI | $(run_link "$ci_run") |"
    echo "| Nightly | $(run_link "$nightly_run")${nightly_note:+ ($nightly_note)} |"
    for app in "${apps[@]}"; do echo "| ${app%%|*} | $(run_link "${app##*|}") |"; done
    echo "| Version before | ${latest:-none} |"
    echo "| Stored wallet formats changed | $formats |"
    echo "| Update of existing wallets | $plan_result |"
    echo "| Time as a pre-release | $age h |"
    echo
    echo "</details>"
    echo "<!-- /promotion-record -->"
  } > "$record"
fi
