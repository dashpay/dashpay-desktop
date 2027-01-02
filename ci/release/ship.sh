#!/usr/bin/env bash
# One command that takes a commit of main to a released stable version (docs/release/STABLE-SIGNING.md, "Ship a version").
#
#   ci/release/ship.sh vX.Y.Z --repo owner/name [--commit SHA] [--wait] [--again STEP] [--plan-result URL]
#
# Every call reads the state from GitHub, does each step that is ready and says what it waits for. Nothing is remembered
# here, so it can be stopped and called again at any time, also on another machine. --wait keeps calling itself every five
# minutes until a person is needed, something failed or the version is out.
#
#   tag           needs --commit: checks version and notes, then signs and pushes the tag, which starts the build
#   build, tests  the tag's Release run, full CI and Nightly on its commit; starts what is missing. A failed build is
#                 re-run once: its downloads fail now and then. Failed tests are for a person to look at, and so is
#                 whatever somebody cancelled
#   apps          as soon as the build is done, whatever else is missing: the app tests of its files on macOS, Windows and
#                 Linux. Only the Windows installer changes afterwards, by its signature. The signing run and the publication
#                 don't wait for them, but one that failed stops both, and Latest needs all three. When a stored format of the
#                 wallet changed, the test plan (docs/release/CHECKLIST.md, section 7) can start now too: the line for its
#                 result is printed
#   windows       STOP: the Windows signature, unless --azure selects the approved Azure Artifact Signing path
#   sign          starts the signing run. STOP: the approval of the owner (PastaPastaPasta), never of an agent
#   publish       the pre-release under test; started again up to twice, since it continues where it stopped
#   signed files  while it is published: the signed Windows installer is accepted, installs and starts, and the version
#                 before is offered this one by a stand-in for github.com and updates to it, on macOS and Linux. One of these two
#                 may still wait for a machine at the promotion, when the other is green; it is followed afterwards
#   promote       promote.sh, if its gate passes: it compares the published files with the tested ones. An app test that did not
#                 run after the build runs on the published files instead. STOP: --plan-result is needed, see above
#   update        the version before is offered this one, installs it and restarts, on macOS and Linux. If that fails, the
#                 command to take the version back is printed: nothing is taken back by itself
#
# --again sign|publish|macos|windows|linux|update starts a failed step anew, once somebody knows why it failed. Once the version is
# published, macos, windows and linux test the published files, and then the start test of the signed installer is not needed.
#
# Exit codes: 0 released and the updates tested, 10 waiting for a run, 11 a person is needed, 1 something failed.
set -euo pipefail

tag='' repo='' commit='' wait_for_it=0 again='' azure=0 plan='' args=("$@")
while (($#)); do
  case "$1" in
    --repo) repo=${2:?}; shift 2 ;;
    --commit) commit=${2:?}; shift 2 ;;
    --again) again=${2:?}; shift 2 ;;
    --azure) azure=1; shift ;;
    --plan-result) plan=${2:?}; shift 2 ;;
    --wait) wait_for_it=1; shift ;;
    v*) tag=$1; shift ;;
    *) echo "ship: unknown option: $1" >&2; exit 1 ;;
  esac
done
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "::error::ship: $*" >&2; exit 1; }
# shellcheck source=ci/release/gate-lib.sh
source "$here/gate-lib.sh"
# shellcheck source=ci/release/fetch-lib.sh
source "$here/fetch-lib.sh"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "name a stable version vX.Y.Z (got '$tag')"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "--repo must be owner/name"
[[ -z "$again" || "$again" =~ ^(sign|publish|macos|windows|linux|update)$ ]] || die "--again takes sign, publish, macos, windows, linux or update"
version=${tag#v}
cd "$here/../.."

if ((wait_for_it)); then
  passes=() rc=0
  for a in "${args[@]}"; do [[ "$a" == --wait ]] || passes+=("$a"); done
  while :; do
    rc=0
    "$here/ship.sh" "${passes[@]}" || rc=$?
    ((rc == 10)) || exit "$rc"
    # --again and --commit are for the first pass only.
    passes=("$tag" --repo "$repo")
    ((azure)) && passes+=(--azure)
    [[ -z "$plan" ]] || passes+=(--plan-result "$plan")
    sleep "${DW_POLL_SECONDS:-300}"
  done
fi

say() { echo "ship: $*"; }
stop() { say "$2"; exit "$1"; }
url() { echo "https://github.com/$repo/actions/runs/$1"; }
# api ARGS...: gh api, tried again when GitHub has a bad moment. A 404 is an answer: status 44. gh prints the body of an error
# to stdout too, so only the answer of the attempt that worked is passed on.
api() {
  local n err out
  err=$(mktemp)
  for n in 1 2 3; do
    if out=$(gh api "$@" 2> "$err"); then rm -f "$err"; [[ -z "$out" ]] || printf '%s\n' "$out"; return 0; fi
    if grep -q 'HTTP 404' "$err"; then rm -f "$err"; return 44; fi
    [[ $n == 3 ]] || sleep "${DW_RETRY_SECONDS:-5}"
  done
  cat "$err" >&2
  rm -f "$err"
  die "GitHub does not answer: gh api $1"
}
# GitHub's times are whole seconds, so the ID decides between two runs of the same one.
# newest WORKFLOW QUERY JQ-CONDITION: the newest such run as "status conclusion id attempt title", or nothing. Always assigned to a
# variable first: bash ignores a failure inside <<< "$(...)" or [[ $(...) ]], and no answer would pass for no run.
newest() {
  api "repos/$repo/actions/workflows/$1/runs?per_page=100&$2" \
    --jq "[.workflow_runs[] | select($3)] | sort_by(.created_at, .id) | last // empty | \"\(.status) \(.conclusion) \(.id) \(.run_attempt) \(.display_title)\"" ||
    { [[ $? -ne 44 ]] || echo "::error::ship: $repo has no workflow $1" >&2; exit 1; }
}
# The functions of gate-lib.sh ask again too.
gate_api() { api "$@"; }
on_main="event=workflow_dispatch&branch=main"
waiting=() later=
# start WHAT WORKFLOW REF QUERY JQ-CONDITION SEEN [-f k=v ...]: dispatches the workflow and waits until the run is listed, so
# that the next call sees it and does not start a second one. SEEN is the newest run that the caller knew, or empty: when
# there is another one now, somebody else was faster, and nothing is started. Two people can still start one each in the same
# second. Then the newest counts, as everywhere here, and the older one is named so that a person can reject or cancel it.
# With `later` set, a run that cannot be started is no failure, and `later` says when it is tried again.
start() {
  local what=$1 workflow=$2 ref=$3 query=$4 condition=$5 seen=$6 before run n twice
  shift 6
  before=$(newest "$workflow" "$query" "$condition")
  read -r _ _ n _ <<< "$before"
  if [[ "${n:-}" != "$seen" ]]; then
    say "somebody else has just started $what: $(url "$n")"
    waiting+=("$what")
    return
  fi
  if ! gh workflow run "$workflow" -R "$repo" --ref "$ref" "$@" > /dev/null; then
    [[ -n "$later" ]] || die "cannot start $what"
    say "cannot start $what; $later"
    waiting+=("$what to start")
    return
  fi
  for n in 1 2 3 4 5 6 7 8 9 10 11 12; do
    run=$(newest "$workflow" "$query" "$condition")
    [[ -z "$run" || "$(cut -d' ' -f3 <<< "$run")" == "$(cut -d' ' -f3 <<< "$before")" ]] || break
    [[ $n != 12 ]] || die "$what was started, but its run does not appear: look at https://github.com/$repo/actions before calling this again"
    sleep "${DW_RETRY_SECONDS:-5}"
  done
  read -r _ _ n _ <<< "$run"
  say "started $what: $(url "$n")"
  twice=$(api "repos/$repo/actions/workflows/$workflow/runs?per_page=100&$query" \
    --jq "[.workflow_runs[] | select($condition) | select(.id < $n and (.status | IN(\"queued\", \"waiting\", \"pending\", \"requested\"))) | .id] | .[]") || die "cannot list the runs of $workflow"
  for before in $twice; do
    say "$what was started twice at the same time. Only $(url "$n") counts; reject or cancel $(url "$before")"
  done
  waiting+=("$what")
}

failed=()
# wanted WHAT WORKFLOW WORD JQ-CONDITION [-f k=v ...]: the newest such test on main counts. It is started when there is none, and
# with --again WORD when it has ended (`update`: when it has failed). The title of the run that counts goes to `counts`; it is
# empty when one was started. `prepare` names a function that puts further inputs into `more`, when it is known that they are needed.
# With `may_wait`, an update test that never_ran goes to `open` instead of `waiting`. With `known_only`, nothing is started that
# has no run yet.
prepare='' more=() may_wait='' known_only='' open=()
wanted() {
  local what=$1 workflow=$2 word=$3 condition=$4 line status conclusion id runs
  shift 4
  line=$(newest "$workflow" "$on_main" "$condition")
  read -r status conclusion id _ counts <<< "$line"
  [[ -n "${id:-}" || -z "$known_only" ]] || return 0
  if [[ -z "${id:-}" ]] || [[ "$again" == "$word" && "$status" == completed && ( "$word" != update || "$conclusion" != success ) ]]; then
    counts=
    [[ -z "$prepare" ]] || "$prepare"
    start "$what" "$workflow" main "$on_main" "$condition" "${id:-}" "$@" ${more[@]+"${more[@]}"}
  elif [[ "$status" != completed ]]; then
    if [[ -n "$may_wait" && "$word" == update ]]; then
      runs=$(api "repos/$repo/actions/workflows/$workflow/runs?per_page=100&$on_main" \
        --jq "[.workflow_runs[] | select($condition)] | sort_by(.created_at, .id) | reverse | .[] | \"\(.status) \(.conclusion) \(.id) \(.run_attempt)\"") || die "cannot list the runs of $workflow"
      if never_ran <<< "$runs"; then open+=("$what: $(url "$id")"); return; fi
    fi
    waiting+=("$what: $(url "$id")")
  elif [[ "$conclusion" != success ]]; then
    failed+=("$what ended '$conclusion': $(url "$id"); to run it anew: --again $word")
  fi
}
titled() { echo ".display_title == \"$1\""; }
# early_run NAME BUILD: the app test of that build's files, whatever checksum its title names: the run itself refuses a wrong one.
early_run() { printf '%s\n' ".display_title | test(\"\\\\A$1 of ${tag//./[.]}, build $2, files [0-9a-f]{64}\\\\z\")"; }
# files_of_build: the checksum over the files of the build goes to `files`. It downloads the build's signing inputs.
files=
# shellcheck disable=SC2329 # called through `prepare`
files_of_build() {
  local dir
  if [[ -z "$files" ]]; then
    dir=$(mktemp -d)
    say "reading the files of the build, about 500 MB"
    files=$(ci/release/build-files.sh --tag "$tag" --sha "$sha" --run-id "$build" --repo "$repo" --out "$dir/files" 2> "$dir/log") ||
      { cat "$dir/log" >&2; rm -rf "$dir"; die "cannot read the files of the build $(url "$build")"; }
    rm -rf "$dir"
  fi
  more=(-f files="$files")
}
# signed_tests SUMS MANIFEST [RUN]: what only the signed files can show, with their SHA256SUMS and update manifest. RUN signed them,
# and they are taken from there while they are not published yet.
signed_tests() {
  local from=() test workflow name
  [[ -z "${3:-}" ]] || from=(-f signing="$3")
  if [[ "$start_test" == 1 ]]; then
    wanted "the Windows start test" rc-smoke.yml windows "$(titled "$(start_title "$tag" "$1")")" -f tag="$tag" -f sha="$sha" -f sums="$1" -f check=start ${from[@]+"${from[@]}"}
  fi
  previous
  [[ -n "$before" ]] || return 0
  for test in "${update_tests[@]}"; do
    IFS='|' read -r workflow name <<< "$test"
    wanted "the $name update test before the release" "$workflow" update "$(titled "$(offer_title "$name" "$before" "$tag" "$2")")" \
      -f tag="$before" -f sha="$old" -f update_to="$version" -f manifest="$2" ${from[@]+"${from[@]}"}
  done
}
# previous: the version before goes to `before` and its commit to `old`.
previous() {
  version_before "$tag"
  [[ -z "$passed_over" ]] || say "$passed_over"
  [[ -n "$before" ]] || return 0
  git fetch --quiet origin "+refs/tags/$before:refs/tags/$before"
  old=$(git rev-parse "refs/tags/$before^{commit}")
}

git fetch --quiet origin '+refs/heads/main:refs/remotes/origin/main'
git diff --quiet refs/remotes/origin/main -- ci/release && [[ -z "$(git status --porcelain -- ci/release)" ]] ||
  die "ci/release differs from main: run this from an up-to-date checkout of main"

# has_route COMMIT: publishing runs the workflow of the tag. From an older commit, its runs would not be found by their title.
has_route() {
  local text
  text=$(git show "$1:.github/workflows/release-publish-signed.yml") || die "cannot read release-publish-signed.yml at $1"
  [[ "$text" == *"from signing run"* ]]
}

# --- tag
there=$(git ls-remote origin "refs/tags/$tag") || die "cannot read the tags of the remote"
if [[ -z "$there" ]]; then
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || stop 11 "$tag does not exist yet. Choose a commit of main and name it: --commit <full SHA>"
  git merge-base --is-ancestor "$commit" refs/remotes/origin/main || die "$commit is not on main"
  has_route "$commit" || die "$commit is from before the pre-release route: its release-publish-signed.yml cannot be followed. Choose a newer commit"
  require_newer "$tag"
  require_no_hold
  [[ "$(git show "$commit:rust/crates/dw-app/tauri.conf.json" | jq -r .version)" == "$version" ]] || die "the app's version at $commit is not $version"
  git cat-file -e "$commit:docs/release/$version-notes.md" 2> /dev/null || die "there is no docs/release/$version-notes.md at $commit"
  # One that is only here is from a call that stopped before the push, or a mistake.
  mine=$(git rev-parse -q --verify "refs/tags/$tag^{commit}") || mine=
  [[ -z "$mine" || "$mine" == "$commit" ]] || die "there is a tag $tag here that was never pushed, and it names $mine. If it is a mistake: git tag -d $tag"
  git tag ${mine:+-f} -s -m "DashPay Desktop $version" "$tag" "$commit" > /dev/null
  git push --quiet origin "refs/tags/$tag"
  say "tagged $commit as $tag"
fi
git fetch --quiet origin "+refs/tags/$tag:refs/tags/$tag"
sha=$(git rev-parse "refs/tags/$tag^{commit}")
[[ -z "$commit" || "$commit" == "$sha" ]] || die "$tag names $sha already, not $commit"

release=$(api "repos/$repo/releases/tags/$tag") || { [[ $? -eq 44 ]] || exit 1; release=; }
page=$(state_of <<< "${release:-null}") || die "cannot tell what the page of $tag says"
if [[ "$page" == taken-back ]]; then
  [[ "$(jq .prerelease <<< "$release")" == true ]] ||
    stop 1 "$tag was taken back, but it is a full release and may be offered to installed copies. Take it back again now: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
  stop 1 "$tag was taken back and is not released again. Ship the fix as the next version"
fi
latest=
read_latest
if [[ -n "$latest" ]] && newer "$latest" "$tag"; then
  if [[ -n "$release" && "$(jq .prerelease <<< "$release")" == false ]]; then
    [[ "$page" =~ ^(promoted|released)$ ]] ||
      stop 1 "$tag is a full release, but never passed its gate. Take it back: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
    stop 0 "$tag was released, and $latest came after it. Nothing is left to do for $tag"
  fi
  stop 1 "$latest is Latest already, so $tag cannot be released any more. Ship the next version"
fi

# --- build, sign, publish: until the pre-release is there
if [[ -z "$release" ]]; then
  has_route "$sha" || stop 1 "$tag is on $sha, from before the pre-release route: ship it the older way (docs/release/STABLE-SIGNING.md)"
  line=$(newest release.yml "branch=$tag&event=push&head_sha=$sha" "true")
  read -r status conclusion build attempt _ <<< "$line"
  if [[ -z "${build:-}" ]]; then
    waiting+=("the build of $tag to start")
  elif [[ "$status" != completed ]]; then
    waiting+=("the build: $(url "$build")")
  elif [[ "$conclusion" != success ]]; then
    [[ "$conclusion" =~ ^(failure|timed_out)$ ]] ||
      stop 1 "the build ended '$conclusion': $(url "$build"). Somebody may have meant that. If not, re-run it there and call this again"
    ((attempt == 1)) || stop 1 "the build failed twice: $(url "$build")"
    api -X POST "repos/$repo/actions/runs/$build/rerun-failed-jobs" --silent || die "cannot re-run the build's failed jobs"
    say "the build failed, and its failed jobs run once more: $(url "$build")"
    waiting+=("the build's second attempt")
    conclusion=
  fi
  # The newest request for this commit counts, whatever Windows signature it names: one that was rejected or still waits is not
  # made again because somebody pushed another signature, and one that signed is published.
  signing=".display_title | startswith(\"Sign $tag at $sha for a pre-release, \")"
  built=$([[ "${conclusion:-}" == success ]] && echo 1 || echo 0)

  if ((built)); then
    prepare=files_of_build
    for test in "${app_tests[@]}"; do
      IFS='|' read -r workflow name word <<< "$test"
      wanted "the $name of the build" "$workflow" "$word" "$(early_run "$name" "$build")" -f tag="$tag" -f sha="$sha" -f build="$build"
      [[ -n "$files" || -z "$counts" ]] || said=${counts##* }
    done
    prepare='' more=()
    if ((${#failed[@]})); then
      printf 'ship: %s\n' "${failed[@]}"
      line=$(newest release-sign-stable.yml "$on_main" "$signing")
      read -r status _ signed _ <<< "$line"
      [[ -z "${signed:-}" || "$status" == completed ]] || say "reject the signing run, or cancel it if it was approved: $(url "$signed")"
      stop 1 "this publishes nothing of $tag, and a publication that runs already makes only the pre-release. If the version is at fault, ship the fix as the next one: a tag is never moved"
    fi
    # Neither the signing nor the publication waits for them.
    ((!${#waiting[@]})) || say "none of the app tests has failed. Still open, and needed before $tag is Latest: $(printf '%s; ' "${waiting[@]}")Call this again right before the signing is approved"
    waiting=()
    taken_back_since "$latest" "$tag"
    changed_formats "$sha"
    if [[ -n "$plan_from" && -z "$plan" ]]; then
      say "a stored format of the wallet changed, so $tag needs its test plan (docs/release/CHECKLIST.md, section 7), and it can start now: $formats"
      say "when every step has passed, write the result in an issue or a comment of this repository and give its address with --plan-result:"
      for old in $plan_from; do echo "  Test plan passed: $old to $tag, build files ${files:-$said}"; done
    fi
  fi

  for wf in ci.yml nightly.yml; do
    counted_run "$wf" "$sha"
    if [[ -z "$counted" ]]; then
      # None yet, or only the small suite that a merge ran.
      # One that was dispatched on this commit but does not count, for example from a branch, is no reason to wait.
      line=$(newest "$wf" "head_sha=$sha" '.event == "workflow_dispatch"')
      read -r _ _ id _ <<< "$line"
      start "$wf on $tag" "$wf" "$tag" "head_sha=$sha" '.event == "workflow_dispatch"' "${id:-}"
    elif [[ "$counted" != completed* ]]; then
      waiting+=("$wf: $(url "${counted##* }")")
    elif [[ "$counted" != "completed success "* ]]; then
      stop 1 "$wf is red on $tag: $(url "${counted##* }"). Find out why. If it was no fault of the version, re-run its failed jobs and call this again"
    fi
  done

  exe=win/dashpay-desktop-$version-windows-x64-setup.exe.pem
  win=$(api "repos/$repo/git/ref/heads/detached-sigs/$tag" --jq .object.sha) || { [[ $? -eq 44 ]] || exit 1; win=; }
  if [[ -n "$win" ]]; then
    found=$(api "repos/$repo/git/trees/$win?recursive=1" --jq "[.tree[].path | select(. == \"$tag/$exe\" or . == \"$exe\")] | length") ||
      { [[ $? -eq 44 ]] || exit 1; stop 10 "GitHub names commit $win on detached-sigs/$tag, but does not show its files yet"; }
    [[ "$found" == 1 ]] || win=
  fi
  ((azure)) && win=
  if ((built && !azure)) && [[ -z "$win" ]]; then
    ((!${#waiting[@]})) || say "waiting for ${waiting[*]}"
    stop 11 "the Windows signature is missing. On the machine with the key, from an up-to-date main:
  ci/release/windows-signature.sh $tag --run-id $build --repo $repo"
  fi
  ((!${#waiting[@]})) || stop 10 "waiting for $(printf '%s; ' "${waiting[@]}")"

  line=$(newest release-sign-stable.yml "event=workflow_dispatch&branch=main" "$signing")
  read -r status conclusion signed _ title <<< "$line"
  if [[ -z "${signed:-}" || "$again" == sign && "$status" == completed ]]; then
    require_no_hold
    win_input=$win
    ((azure)) && win_input=
    start "the signing run" release-sign-stable.yml main "event=workflow_dispatch&branch=main" "$signing" "${signed:-}" \
      -f tag="$tag" -f tag_sha="$sha" -f release_run_id="$build" -f windows_sig_ref="$win_input" -f route=prerelease
    stop 11 "it needs the approval of the owner (PastaPastaPasta), for commit $sha. Only the owner approves; no agent does. Its list: docs/release/STABLE-SIGNING.md, \"What the approver checks\""
  fi
  [[ "$title" == *" for a pre-release, build $build, Windows signature "* ]] ||
    stop 1 "the signing run is for another build than $build: $(url "$signed"). Reject it if it still waits. To sign this build: --again sign"
  expected_win=${win:-Azure Artifact Signing}
  [[ "$title" == *", Windows signature $expected_win" ]] ||
    say "the signing run names another Windows signature than the expected $expected_win. To use that one, the run must have ended: --again sign"
  if [[ "$status" == waiting ]]; then
    require_no_hold
    stop 11 "the signing run waits for the approval of the owner (PastaPastaPasta), for commit $sha. Only the owner approves; no agent does: $(url "$signed")"
  elif [[ "$status" != completed ]]; then
    stop 10 "waiting for the signing run: $(url "$signed")"
  elif [[ "$conclusion" != success ]]; then
    stop 1 "the signing run ended '$conclusion': $(url "$signed"). If the approver rejected it, the reason is there. To sign anew: --again sign"
  fi

  publishing=".display_title == \"Publish $tag from signing run $signed\""
  runs=$(api "repos/$repo/actions/workflows/release-publish-signed.yml/runs?per_page=100&branch=$tag&event=workflow_dispatch" \
    --jq "[.workflow_runs[] | select($publishing)] | length") || die "cannot list the publishing runs of $tag"
  line=$(newest release-publish-signed.yml "branch=$tag&event=workflow_dispatch" "$publishing")
  read -r status conclusion published _ <<< "$line"
  [[ "${status:-}" != waiting ]] || stop 11 "the publication waits for an approval: $(url "$published")"
  [[ -z "${published:-}" || "$status" == completed ]] || stop 10 "waiting for the publication: $(url "$published")"
  if [[ "${conclusion:-}" == success ]]; then
    # It can have ended since the release was looked for above.
    api "repos/$repo/releases/tags/$tag" --silent || { [[ $? -eq 44 ]] || exit 1; die "the publishing run succeeded, but there is no release $tag: $(url "$published")"; }
    stop 10 "$tag was published just now; the next call goes on with it"
  fi
  if [[ -n "${published:-}" && "$again" != publish ]]; then
    [[ "$conclusion" =~ ^(failure|timed_out)$ ]] ||
      stop 1 "the publication ended '$conclusion': $(url "$published"). Somebody may have meant that. To go on with it: --again publish"
    ((runs < 3)) || stop 1 "publishing failed $runs times: $(url "$published"). To try once more: --again publish"
  fi
  [[ -z "${published:-}" ]] || say "publishing failed and starts again where it stopped; the failed run: $(url "$published")"
  start "the publication" release-publish-signed.yml "$tag" "branch=$tag&event=workflow_dispatch" "$publishing" "${published:-}" \
    -f tag="$tag" -f release_run_id="$build" -f sign_run_id="$signed"
  # The signed files are there already, so what only they can show is tested meanwhile. What does not start here starts after
  # the publication.
  dir=$(mktemp -d)
  if ci/release/signed-files.sh --tag "$tag" --repo "$repo" --signing "$signed" --out "$dir/files" > "$dir/log" 2>&1; then
    start_test=1 later="it is tried again once the version is published"
    signed_tests "$(sha256 < "$dir/files/SHA256SUMS")" "$(sha256 < "$dir/files/stable-update.json")" "$signed"
  else
    cat "$dir/log"
    say "the signed files cannot be read from the signing run; their tests start once they are published"
  fi
  rm -rf "$dir"
  ((!${#failed[@]})) || printf 'ship: %s\n' "${failed[@]}"
  stop 10 "waiting for $(printf '%s; ' "${waiting[@]}")"
fi

# --- the tests of the published files that have not run yet, and the promotion
digest_of() { jq -r --arg n "$1" '.assets[] | select(.name == $n) | .digest | ltrimstr("sha256:")' <<< "$release"; }
manifest=$(digest_of stable-update.json)
if [[ "$latest" != "$tag" || "$page" != promoted ]]; then
  sums=$(digest_of SHA256SUMS) start_test=0
  line=$(newest release.yml "branch=$tag&event=push&head_sha=$sha" "true")
  read -r _ _ build _ <<< "$line"
  for test in "${app_tests[@]}"; do
    IFS='|' read -r workflow name word <<< "$test"
    wanted "the $name" "$workflow" "$word" "($(titled "$(late_title "$name" "$tag" "$sums")")) or ($(early_run "$name" "${build:-none}"))" -f tag="$tag" -f sha="$sha" -f sums="$sums"
    [[ "$word" != windows || "$counts" != *", build "* ]] || start_test=1
  done
  may_wait=1
  signed_tests "$sums" "$manifest"
  may_wait=
  if ((${#failed[@]})); then
    printf 'ship: %s\n' "${failed[@]}"
    stop 1 "if the version is at fault, say so on its page: ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo"
  fi
  ((${#open[@]} < ${#update_tests[@]})) || waiting+=("one of the update tests before the release, which have not started: ${open[*]}")
  ((!${#waiting[@]})) || stop 10 "waiting for $(printf '%s; ' "${waiting[@]}")"
  ((!${#open[@]})) || say "not started yet, and followed after the promotion: ${open[*]}"
  rc=0
  answer=$("$here/promote.sh" "$tag" --repo "$repo" ${plan:+--plan-result "$plan"} 2>&1) || rc=$?
  echo "$answer"
  [[ $rc -eq 0 || "$answer" != *--plan-result* ]] || stop 11 "$tag needs the result of its test plan; the reason is above"
  if ((rc && ${#open[@]})); then
    # A test that starts while the gate runs is one that the gate refuses, and nothing has failed.
    again='' open=() failed=() start_test=0 known_only=1 may_wait=1
    signed_tests "$sums" "$manifest"
    ((!${#failed[@]})) || printf 'ship: %s\n' "${failed[@]}"
    ((${#failed[@]} + ${#open[@]})) || stop 10 "an update test before the release got its machine while the gate ran; the next call goes on with it"
  fi
  ((rc == 0)) || stop 1 "the promotion of $tag did not finish; the reason is above"
fi

# --- the update from the version before
# The newest older one that counts as released for promote.sh too: one without an update manifest updates to nothing.
# A test from before the release that had not started at the promotion is followed to its end.
waiting=() failed=() start_test=0 known_only=1
signed_tests "" "$manifest"
known_only=
[[ -n "$before" ]] || stop 0 "$tag is released. No released version is older, so there is no update to test"
for test in "${update_tests[@]}"; do
  IFS='|' read -r workflow name <<< "$test"
  wanted "the $name update test" "$workflow" update "$(titled "$name update test from $before to $tag")" -f tag="$before" -f sha="$old" -f update_to="$version"
done
if ((${#failed[@]})); then
  printf 'ship: %s\n' "${failed[@]}"
  stop 1 "$tag is Latest, and installed copies are offered it. If the update is at fault, take it back now:
  ci/release/promote.sh --take-back $tag --reason \"...\" --repo $repo
If the test was, run it anew: --again update"
fi
((!${#waiting[@]})) || stop 10 "$tag is released. Waiting for $(printf '%s; ' "${waiting[@]}")"
stop 0 "$tag is released, and $before updates to it on macOS and Linux. To start by hand: the update test on Windows (docs/release/CHECKLIST.md, section 7)"
