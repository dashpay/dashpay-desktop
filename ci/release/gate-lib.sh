# shellcheck shell=bash disable=SC2034,SC2154 # the variables are shared with the script that sources this
# What stable-gate.sh (may the tag be signed?) and promotion-gate.sh (may the release become Latest?) both require.
# Sourced, with `repo` set and a `die` that ends the script: whatever cannot be read is a refusal.

# The app tests a pre-release must pass: workflow, the start of the run's title, and a word for the command line.
app_tests=("macos-qa.yml|macOS app test|macos" "rc-smoke.yml|Windows app test|windows" "linux-smoke.yml|Linux app test|linux")
# The update tests, before a version is Latest and after: workflow and system.
update_tests=("macos-qa.yml|macOS" "linux-smoke.yml|Linux")
# The titles of the runs that count, as the workflows' `run-name` writes them. An app test ran on the published files, or right after the
# build on files that promotion-gate.sh proves to be the same.
late_title() { echo "$1 of $2, SHA256SUMS $3"; }                # NAME TAG SUMS
early_title() { echo "$1 of $2, build $3, files $4"; }          # NAME TAG RUN FILES
start_title() { late_title "Windows start test" "$1" "$2"; }    # TAG SUMS
offer_title() { echo "$1 update test before release from $2 to $3, update manifest $4"; } # SYSTEM OLD TAG MANIFEST

# never_ran: stdin has the runs of one test, the newest first, as "status conclusion id attempt". Has the newest one not started yet, on
# its first attempt? No older one may say anything else than green: a test that failed is not hidden by starting it anew. GitHub
# calls a run `queued` again when somebody re-runs it, and these workflows have one job, so nothing else does.
never_ran() {
  awk '{ idle = $1 ~ /^(queued|pending|waiting|requested)$/ && $4 == 1 }
    NR == 1 { newest = idle } NR > 1 && !idle && $1 " " $2 != "completed success" { other = 1 } END { exit !(newest && !other) }'
}

# runs_of WORKFLOW JQ-CONDITION: the dispatched runs on main that meet it, the newest first, as "status conclusion id attempt commit title". One
# line each: a title is made from what somebody typed, and a line break in it would add a run that never was.
runs_of() {
  gh api "repos/$repo/actions/workflows/$1/runs?event=workflow_dispatch&branch=main&per_page=100" \
    --jq "[.workflow_runs[] | select($2)] | sort_by(.created_at, .id) | reverse | .[] | \"\(.status) \(.conclusion) \(.id) \(.run_attempt) \(.head_sha) \(.display_title | gsub(\"[\\r\\n]\"; \"?\"))\"" ||
    die "cannot list the runs of $1"
}
# gate_api: how the functions here read GitHub. ship.sh asks again when GitHub has a bad moment.
gate_api() { gh api "$@"; }

# counted_run WORKFLOW COMMIT: the newest run of ci.yml or nightly.yml on the commit goes to `counted` as "status
# conclusion id", or empty when there is none. A green run counts only when its suites passed: most merges run ci.yml's small
# suite, a scheduled run of it may run nothing (docs/ci.md, "Main"), and nightly.yml skips its suites when an earlier run on
# the commit had passed them. One of those is passed over for an older run. Sets nightly_note, the earlier nightly runs that
# were not green.
counted_run() {
  local wf=$1 runs run missing older want='["Rust tests (Linux)", "UI tests (Playwright, axe)", "Tauri E2E (tauri-driver, Linux)"]'
  # nightly.yml's `decide` skips all of its suites or none.
  [[ "$wf" == ci.yml ]] || want='["Regtest suites (T1)"]'
  runs=$(gh api "repos/$repo/actions/workflows/$wf/runs?head_sha=$2&per_page=100" \
    --jq '[.workflow_runs[] | select(.event != "pull_request")] | sort_by(.created_at, .id) | reverse | .[] | "\(.status) \(.conclusion) \(.id)"') ||
    die "cannot list the $wf runs on $2"
  counted=
  while read -r run; do
    if [[ "$run" == "completed success "* ]]; then
      missing=$(gh api "repos/$repo/actions/runs/${run##* }/jobs?per_page=100" \
        --jq "$want - [.jobs[] | select(.conclusion == \"success\") | .name] | length") || die "cannot list the jobs of $wf run ${run##* }"
      [[ "$missing" == 0 ]] || continue
    fi
    counted=$run
    break
  done <<< "$runs"
  [[ "$wf" == nightly.yml ]] || return 0
  older=$(awk 'NR > 1 && $0 !~ /^completed success / { printf "%s%s (%s)", sep, $3, ($1 == "completed" ? $2 : $1); sep = ", " }' <<< "$runs")
  nightly_note=${older:+earlier nightly runs on this commit that were not green: $older}
}

# require_green COMMIT TAG: the runs of ci.yml and nightly.yml that count succeeded. They go to ci_run and nightly_run.
require_green() {
  local wf
  for wf in ci.yml nightly.yml; do
    counted_run "$wf" "$1"
    [[ "$counted" == "completed success "* ]] ||
      die "$wf is not green on $1 (newest run that counts: ${counted:-none}); run it with: gh workflow run $wf --ref $2"
    if [[ "$wf" == ci.yml ]]; then ci_run=${counted##* }; else nightly_run=${counted##* }; fi
  done
}

# require_no_hold: no open issue is labelled release-blocker or release-hold.
require_no_hold() {
  local label open
  for label in release-blocker release-hold; do
    open=$(gh api "repos/$repo/issues?state=open&labels=$label&per_page=100" --jq '[.[].number | tostring] | join(" ")') ||
      die "cannot list the open $label issues"
    [[ -z "$open" ]] || die "open $label issues: $open"
  done
}

# state_of: what the title and the page of the release on stdin (GitHub's JSON) say: under-test, taken-back, promoted or
# released. A version that is taken back says so in its title too. A promotion never writes the title, so the word stays
# when the promotion's page goes over the warning.
title_mark=" (taken back)"
has_title_mark() { [[ "$(jq -r '.name // ""')" == *"$title_mark" ]]; }
page_of() { jq -r '.body // ""' | python3 -I "$here/release-page.py" state; }
state_of() {
  local json
  json=$(cat)
  if has_title_mark <<< "$json"; then echo taken-back; else page_of <<< "$json"; fi
}

# read_latest: the tag of the Latest release goes to `latest`, empty when there is none. Only a 404 means none.
read_latest() {
  local err rc=0
  err=$(mktemp)
  latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name 2> "$err") || rc=$?
  if ((rc)); then
    grep -q 'HTTP 404' "$err" || { cat "$err" >&2; rm -f "$err"; die "cannot read the Latest release"; }
    latest=
  fi
  rm -f "$err"
}

# newer A B: version A is newer than version B.
newer() { [[ "$1" != "$2" && "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1.2,1n -k2,2n -k3,3n | tail -1)" == "$1" ]]; }

# is_out FILE: does the full release in FILE count as released? Otherwise the reason goes to `why`. One that is under test or
# taken back was made a full release by hand; one that the workflow did not publish with the signed update manifest
# (release-publish.sh, DW_ALLOW_UNSIGNED_STABLE) would leave installed copies without updates.
is_out() {
  local state
  state=$(state_of < "$1") || die "cannot tell what the page of $(jq -r .tag_name "$1") says"
  why=
  case "$state" in
    released | promoted) ;;
    under-test | taken-back) why="its page or title says '$state': somebody made it a full release by hand, and it never passed its gate"; return 1 ;;
    *) die "cannot tell what the page of $(jq -r .tag_name "$1") says" ;;
  esac
  jq -e '.author.login == "github-actions[bot]" and (["stable-update.json", "stable-update.json.asc"] - [.assets[].name] == [])' "$1" > /dev/null ||
    { why="the workflow did not publish it with a signed update manifest"; return 1; }
}
# taken_back_since LATEST TAG: the versions between them that were taken back go to `back`, the oldest first. They may still be
# installed.
taken_back_since() {
  back=$(gh api "repos/$repo/releases" --paginate --jq '.[] | select((.draft | not) and .prerelease and (.tag_name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+$"))
    and (((.body // "") | test("(^|\n)<!-- taken-back -->")) or ((.name // "") | endswith("'"$title_mark"'")))) | .tag_name') ||
    die "cannot list the versions that were taken back"
  back=$(printf '%s\n' "$1" "$back" "$2" | grep . | sort -t. -k1.2,1n -k2,2n -k3,3n -u |
    awk -v from="$1" -v to="$2" '$0 == to { exit } from == "" || seen { print } $0 == from { seen = 1 }')
}

# version_before TAG: the newest older version that is out goes to `before`, empty when there is none: installed copies of it are
# offered TAG. `passed_over` says why newer ones do not count.
version_before() {
  local all v file
  all=$(gate_api "repos/$repo/releases" --paginate --jq '.[] | select((.draft or .prerelease | not) and (.tag_name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+$"))) | .tag_name') ||
    die "cannot list the released versions"
  before='' passed_over='' file=$(mktemp)
  while read -r v; do
    if [[ -z "$v" ]] || ! newer "$1" "$v"; then continue; fi
    gate_api "repos/$repo/releases/tags/$v" > "$file" || die "cannot read the release $v"
    if is_out "$file"; then before=$v; break; fi
    passed_over+="${passed_over:+$'\n'}no update test from $v: $why"
  done < <(sort -t. -k1.2,1nr -k2,2nr -k3,3nr <<< "$all")
  rm -f "$file"
}

# changed_formats COMMIT: compares its stored formats with Latest (`latest`) and with the versions taken back since (`back`). The
# ones that it differs from go to `plan_from`: from each of them, the update of an existing wallet needs the test plan. What was
# compared goes to `compared`, and what changed to `formats`.
changed_formats() {
  local old changed
  compared='' formats='' plan_from=
  for old in $latest $back; do
    git fetch --quiet origin "+refs/tags/$old:refs/tags/$old" || die "cannot fetch the tag $old"
    changed=$("$here/stored-formats.sh" changed "refs/tags/$old" "$1") || die "cannot compare the stored formats of $old and $1"
    compared+="${compared:+, }$old$([[ "$old" == "$latest" ]] || echo " (taken back)")"
    [[ -n "$changed" ]] || continue
    plan_from+="${plan_from:+ }$old"
    formats+="${formats:+; }since $old: $(paste -sd ';' - <<< "$changed" | sed 's/;/; /g')"
  done
  if [[ -z "$compared" ]]; then formats="nothing to compare with"; else formats="${formats:-no} (compared with $compared)"; fi
}

# baseline_of TAG: what the gate compares the stored formats of TAG with.
baseline_of() {
  local latest back
  read_latest
  taken_back_since "$latest" "$1"
  echo "Latest ${latest:-nothing}, taken back ${back:-nothing}" | tr '\n' ' ' | sed 's/ $//'
}

# require_newer TAG: it is newer than the Latest release, whose tag goes to `latest`.
require_newer() {
  read_latest
  [[ -n "$latest" ]] || return 0
  [[ "$latest" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "the Latest release is '$latest', not a stable version"
  [[ "$1" != "$latest" ]] || die "$1 is the Latest release already"
  newer "$1" "$latest" || die "$1 is older than the Latest release, $latest"
}
