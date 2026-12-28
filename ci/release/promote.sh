#!/usr/bin/env bash
# Make a tested stable pre-release the Latest release, or take a bad one back (docs/release/STABLE-SIGNING.md). Nothing
# else in this repository makes a pre-release Latest.
#
#   ci/release/promote.sh vX.Y.Z [--plan-result URL] --repo owner/name
#       runs promotion-gate.sh and refuses unless it passes; then one API call makes the release Latest and replaces the
#       notice on its page by the gate's record. For a version that is released already, it only makes sure that the newest
#       released one is Latest. The gate says when it needs --plan-result, the result of the test plan
#   ci/release/promote.sh --take-back vX.Y.Z --reason "<what is wrong>" --repo owner/name
#       one call makes it a pre-release again and puts a warning on its page, a second one makes the version before it
#       Latest. If there is none, nothing is Latest until the next version. Needs no gate. The version never becomes
#       Latest again
#
# Both can be run again after a failure. Run it from an up-to-date checkout of main, with a login that may edit releases.
# shellcheck disable=SC2016 # jq programs in single quotes
set -euo pipefail

tag=
repo=
reason=
plan=
back=0
while (($#)); do
  case "$1" in
    --take-back) back=1; shift ;;
    --reason) reason=${2:?}; shift 2 ;;
    --plan-result) plan=${2:?}; shift 2 ;;
    --repo) repo=${2:?}; shift 2 ;;
    v*) [[ -z "$tag" ]] || { echo "promote: one version at a time" >&2; exit 1; }; tag=$1; shift ;;
    *) echo "promote: unknown option: $1" >&2; exit 1 ;;
  esac
done
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "::error::promote: $*" >&2; exit 1; }
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "name a stable version vX.Y.Z (got '$tag')"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
# shellcheck source=ci/release/gate-lib.sh
source "$here/gate-lib.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The repository this script is in, whatever directory it is called from.
cd "$here/../.."

release() { gh api "repos/$repo/releases/tags/$1"; }
# edit ID JQ-ARGS...: one PATCH with everything that changes. The release as it is after that goes to edited.json.
edit() {
  local id=$1
  shift
  jq -n "$@" > "$work/edit.json"
  gh api -X PATCH "repos/$repo/releases/$id" --input "$work/edit.json" > "$work/edited.json"
}
latest_is() { # GitHub can answer from before the change for a moment
  local n
  for n in 1 2 3 4 5; do
    read_latest
    [[ "$latest" != "$1" ]] || return 0
    [[ $n == 5 ]] || sleep "${DW_RETRY_SECONDS:-3}"
  done
  return 1
}
# What this script has just done itself. GitHub can answer from before a write for a moment, so these win over what it says.
is_known_out=
is_known_gone=
has_made_latest=0
# newest_released [BEFORE]: the newest version that is out, older than BEFORE if that is given, goes to `newest`, and its
# release to newest.json.
newest_released() {
  local v all n
  for n in 1 2 3 4 5; do
    [[ $n == 1 ]] || sleep "${DW_RETRY_SECONDS:-3}"
    newest=
    all=$(gh api "repos/$repo/releases" --paginate \
      --jq '.[] | select((.draft or .prerelease | not) and (.tag_name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+$"))) | .tag_name') || die "cannot list the releases"
    while read -r v; do
      [[ -n "$v" && "$v" != "$is_known_gone" ]] || continue
      [[ -z "${1:-}" ]] || newer "$1" "$v" || continue
      release "$v" > "$work/newest.json" || die "cannot read the release $v"
      if is_out "$work/newest.json"; then newest=$v; break; fi
      [[ "$v" != "$is_known_out" ]] || break # from before this script promoted it
      echo "::warning::promote: $v does not count: $why. Take it back" >&2
    done < <(sort -t. -k1.2,1nr -k2,2nr -k3,3nr <<< "$all")
    [[ -n "$is_known_out" && "$newest" != "$is_known_out" ]] || return 0
    [[ -z "$newest" ]] || ! newer "$newest" "$is_known_out" || return 0
  done
  die "$is_known_out is released, but GitHub's list does not show it yet, or somebody took it back just now; look at its page, and run this again in a minute"
}
# settle: Latest is the newest version that is out. Two people can work at the same time, and the last write wins, also when
# it is the older version; and when a version is taken back, GitHub falls back to any other full release. So every change
# ends here, whoever came second puts it right, and running this script again does too.
settle() {
  local n
  newest_released
  read_latest
  # The last write of Latest was this script's own, whatever GitHub still answers.
  ((!has_made_latest)) || [[ "$newest" == "$is_known_out" ]] || latest=$is_known_out
  for n in 1 2 3 4; do
    if [[ "$latest" == "$newest" ]]; then
      echo "promote: ${newest:-nothing} is Latest"
      [[ -n "$newest" ]] || echo "promote: no version is released: installed copies find no update until the next one"
      return
    fi
    if [[ -z "$newest" ]]; then
      latest_is "" || die "no version is released, but GitHub names $latest as Latest; check the releases page and run this again, or take $latest back too"
      continue
    fi
    if [[ "$latest" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && "$latest" != "$is_known_gone" ]] && newer "$latest" "$newest"; then
      # Out since a moment, and not on the list yet?
      release "$latest" > "$work/latest.json" || die "cannot read the release $latest"
      if is_out "$work/latest.json"; then echo "promote: $latest is Latest"; return; fi
    fi
    edit "$(jq .id "$work/newest.json")" '{make_latest: "true"}'
    latest_is "$newest" || true
    newest_released # another one can have come out in the meantime
  done
  die "Latest does not settle: it is ${latest:-nothing}, and should be ${newest:-nothing}. Is somebody else changing releases? Run this again"
}

# insist COMMAND...: up to five times. For a write that must not stay undone.
insist() {
  local n
  for n in 1 2 3 4 5; do
    ! "$@" || return 0
    [[ $n == 5 ]] || sleep "${DW_RETRY_SECONDS:-3}"
  done
  return 1
}
# versions_before: what is out before the tag, and what was taken back since. Unlike baseline_of, it says the same before and
# after the tag itself becomes Latest.
versions_before() {
  local back
  newest_released "$tag"
  taken_back_since "$newest" "$tag"
  echo "newest ${newest:-nothing}, taken back ${back:-nothing}" | tr '\n' ' ' | sed 's/ $//'
}

# versions_after: the same, after the write. One answer that did not change can be from before the change, so it takes three.
versions_after() {
  local n now
  for n in 1 2 3; do
    [[ $n == 1 ]] || sleep "${DW_RETRY_SECONDS:-3}"
    now=$(versions_before) || return 1
    [[ "$now" == "$before" ]] || break
  done
  echo "$now"
}

is_taken_back() { # reads the release again
  release "$tag" > "$work/release.json" || die "cannot read the published release $tag"
  [[ "$(page_of < "$work/release.json")" == taken-back && "$(jq .prerelease "$work/release.json")" == true ]] && has_title_mark < "$work/release.json"
}
# withdraw REASON [USE]: writes release.json's warning and title. One call.
withdraw() {
  local name
  jq -r '.body // ""' "$work/release.json" |
    python3 -I "$here/release-page.py" taken-back "$tag" --reason "$1" ${2:+--use "$2"} > "$work/page.md" || return 1
  name=$(jq -r --arg t "$tag" 'if (.name // "") == "" then $t else .name end' "$work/release.json") || return 1
  edit "$(jq .id "$work/release.json")" --rawfile body "$work/page.md" --arg name "${name%"$title_mark"}$title_mark" \
    '{prerelease: true, make_latest: "false", body: $body, name: $name}' || return 1
  echo "promote: $tag is a pre-release again, with a warning on its page"
}
# take_back REASON: a promotion that read the page before this write can still write over it. So this ends only when the
# warning stayed; and one that comes even later finds the title marked and calls this itself.
take_back() {
  local try yes no
  for try in 1 2 3; do
    if ! is_taken_back; then
      newest_released "$tag"
      withdraw "$1" "$newest" || die "GitHub refused to take $tag back, or answered with an error. It may still be offered to installed copies: run this again now"
    fi
    is_known_out=
    has_made_latest=0
    is_known_gone=$tag
    settle
    # One yes can be an answer from before such a write, so it takes three in a row.
    yes=0 no=0
    while ((no < 5)); do
      if is_taken_back; then
        ((++yes < 3)) || return 0
      else
        yes=0 no=$((no + 1))
      fi
      sleep "${DW_RETRY_SECONDS:-3}"
    done
    echo "::warning::promote: $tag does not stay taken back (try $try of 3): is somebody promoting it?" >&2
  done
  die "$tag does not stay taken back: is somebody else changing it? Run this again"
}

if ((back)); then
  ((${#reason} >= 20)) || die "--reason must tell users what is wrong (20 characters or more)"
  take_back "$reason"
  exit 0
fi

[[ -z "$reason" ]] || die "--reason belongs to --take-back"
# The gate that decides is main's, not an older or edited copy.
git fetch --quiet origin '+refs/heads/main:refs/remotes/origin/main'
git diff --quiet refs/remotes/origin/main -- ci/release && [[ -z "$(git status --porcelain -- ci/release)" ]] ||
  die "ci/release differs from main: run this from an up-to-date checkout of main"
release "$tag" > "$work/release.json" || die "$tag has no published release"
if [[ "$(jq .prerelease "$work/release.json")" == false ]]; then
  is_out "$work/release.json" ||
    die "$tag is a full release, but $why. Installed copies may be offered it. Take it back now: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
  echo "promote: $tag is released already"
  read_latest
  [[ "$latest" == "$tag" ]] || require_no_hold
  is_known_out=$tag
  settle
  exit 0
fi
baseline=$(baseline_of "$tag")
before=$(versions_before)
"$here/promotion-gate.sh" --tag "$tag" --repo "$repo" ${plan:+--plan-result "$plan"} --record "$work/record.md" || die "$tag stays a pre-release"
# The gate takes a while. What can change by a click is asked once more, right before the write, and the page last of all.
require_no_hold
require_newer "$tag"
# The gate compared the wallet's formats with those versions. Another one can have others, which the record would not name.
now=$(baseline_of "$tag")
[[ "$now" == "$baseline" ]] || die "the versions to compare with changed from '$baseline' to '$now' while the gate ran; run this again"
while IFS='|' read -r workflow title; do
  [[ -n "$workflow" ]] || continue
  runs=$(runs_of "$workflow" ".display_title == \"$title\"")
  never_ran <<< "$runs" || die "the $title had not started, and did while the gate ran; run this again"
done < "$work/record.md.open"
release "$tag" > "$work/release.json" || die "cannot read the release $tag"
state=$(state_of < "$work/release.json") || die "cannot tell what the page of $tag says"
[[ "$state" == under-test && "$(jq .prerelease "$work/release.json")" == true ]] ||
  die "somebody changed the release $tag while its gate ran, and its page is '$state' now; look at it before you run this again"
jq -r '.body // ""' "$work/release.json" | python3 -I "$here/release-page.py" promoted "$tag" --record "$work/record.md" > "$work/page.md"
failed=0
edit "$(jq .id "$work/release.json")" --rawfile body "$work/page.md" '{prerelease: false, make_latest: "true", body: $body}' || failed=1
# A write can be done although it was answered with an error.
((!failed)) || release "$tag" > "$work/edited.json" || die "the promotion failed, and $tag cannot be read; run this again"
# Another version can come out or be taken back right before the write, and GitHub cannot make a write depend on that. So this
# looks again, and when the formats were compared with other versions, or nobody can tell, the page is again that of a version
# under test.
if ! has_title_mark < "$work/edited.json" && [[ "$(jq .prerelease "$work/edited.json")" == false ]]; then
  after=$(versions_after) || after=unknown
  if [[ "$after" != "$before" ]]; then
    jq -j '.body // ""' "$work/release.json" > "$work/tested.md"
    insist edit "$(jq .id "$work/release.json")" --rawfile old "$work/tested.md" '{prerelease: true, make_latest: "false", body: $old}' ||
      die "the versions before $tag changed from '$before' to '$after' while this promoted it, and it is Latest now: making it a pre-release again failed five times. Take it back now: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
    if ! has_title_mark < "$work/edited.json"; then
      is_known_gone=$tag
      settle
      die "the versions before $tag changed from '$before' to '$after' while this promoted it, so it is a pre-release under test again; run this again"
    fi
  fi
fi
if has_title_mark < "$work/edited.json"; then
  # It is out now. So this writes first, from the answer at hand, and asks GitHub nothing before that worked.
  cp "$work/edited.json" "$work/release.json"
  general="A fault was found in it at the moment it was released. More will follow in the release notes of the next version."
  insist withdraw "$general" ||
    die "$tag was taken back while this promoted it, and it is Latest now: taking it back again failed five times. Take it back now: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
  take_back "$general"
  die "$tag was taken back while this promoted it, so it is taken back again. Its page has a general reason now"
fi
((!failed)) || die "GitHub answered the promotion with an error; run this again"
is_known_out=$tag
has_made_latest=1
settle
