#!/usr/bin/env bash
# Tests phone-candidate-issue.sh with a fake gh: which candidate it reports, and when it opens or closes the issue.
# shellcheck disable=SC2016 # check evaluates its second argument.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
cat >"$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
if [[ $1 == api ]]; then
  [[ $3 == --jq ]] || exit 9
  case $2 in
    */workflows/7/runs*) jq -r "$4" "$FAKE/runs.json" ;;
    */runs/*/jobs*) id=${2#*/runs/}; jq -c "$4" "$FAKE/${id%%/*}.json" ;;
    */releases/tags/*)
      [[ ! -e "$FAKE/down" ]] || { echo '{"message":"Server Error","status":"500"}'; echo "gh: Server Error (HTTP 500)" >&2; exit 1; }
      [[ -e "$FAKE/${2##*/}.release" ]] || { echo '{"message":"Not Found","status":"404"}'; echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
      jq -c "$4" "$FAKE/${2##*/}.release" ;;
    *) exit 9 ;;
  esac
elif [[ $1 == issue && $2 == list ]]; then cat "$FAKE/issues.json"
elif [[ $1 == issue && $2 == view ]]; then cat "$FAKE/issue.json"
else printf '%s\n' "$*" >>"$FAKE/calls"
fi
GH
chmod +x "$work/bin/gh"

# run ID TAG CREATED [CONCLUSION]
run() { jq -n --argjson id "$1" --arg b "$2" --arg at "$3" --arg c "${4:-success}" '{id: $id, head_branch: $b, created_at: $at, conclusion: $c, html_url: "https://x/\($id)"}'; }
# jobs RUN ANDROID SIGN IOS [PUBLISH]: the conclusions of a run's jobs
jobs() {
  jq -n --arg a "$2" --arg s "$3" --arg i "$4" --arg p "${5:-success}" '{jobs: [
    {name: "Windows NSIS .exe", conclusion: "failure", html_url: "https://x/w"},
    {name: "Android APK (unsigned, arm64)", conclusion: $a, html_url: "https://x/a"},
    {name: "Android APK signing (release candidates, CI'"'"'s candidate key)", conclusion: $s, html_url: "https://x/s"},
    {name: "iOS IPA (unsigned, arm64)", conclusion: $i, html_url: "https://x/i"},
    {name: "Publish (releases, continuous, attestations)", conclusion: $p, html_url: "https://x/p"}]}' >"$FAKE/$1.json"
}
# release TAG [apk] [ipa]: the release the tag has, with these phone files
release() {
  local tag=$1 f names=dashpay-desktop.dmg; shift
  for f in "$@"; do [[ $f == apk ]] && names+=" dashpay-mobile-${tag#v}-android-arm64.apk" || names+=" dashpay-mobile-${tag#v}-ios-arm64.ipa"; done
  jq -n --arg n "$names" '{assets: ($n | split(" ") | map({name: .}))}' >"$FAKE/$tag.release"
}
reset() { FAKE=$work/$1; export FAKE; mkdir "$FAKE"; echo '[]' >"$FAKE/issues.json"; : >"$FAKE/calls"; }
runs() { jq -s '{workflow_runs: .}' >"$FAKE/runs.json"; }
# open_issue [HEADLINE]: open, and its body starts with it
open_issue() {
  echo '[{"number": 5, "title": "Nightly failure: phone builds of a release candidate"}]' >"$FAKE/issues.json"
  jq -n --arg u "${1:-v1.0.0-rc.0 was published without a phone app: https://x/0}" '{body: "\($u)\n\nmore", comments: []}' >"$FAKE/issue.json"
}
report() { PATH=$work/bin:$PATH GH_REPO=o/r "$here/phone-candidate-issue.sh" 7 >"$FAKE/out"; }
check() {
  if (eval "$2"); then echo "ok   $1"; else echo "FAIL $1"; cat "$FAKE/calls" "$FAKE/out"; exit 1; fi
}

reset android
{ run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z; run 3 v1.0.0-rc.3-x 2026-12-03T00:00:00Z; } | runs
jobs 1 success success success; release v1.0.0-rc.1 apk ipa
jobs 2 failure skipped success; release v1.0.0-rc.2 ipa
report
check "a failed APK of the newest candidate opens the issue, naming the job" \
  'grep -q "^issue create --title Nightly failure: phone builds of a release candidate --label nightly-failure" "$FAKE/calls" && grep -q "https://x/a" "$FAKE/calls" && grep -q "v1.0.0-rc.2 was published without" "$FAKE/calls"'
check "the desktop jobs and the working phone job are not named" '! grep -qE "https://x/(w|i|s)" "$FAKE/calls"'

reset signing
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z | runs
jobs 1 success failure success; release v1.0.0-rc.1 ipa
open_issue
report
check "a failed signing job counts, on the open issue" 'grep -q "^issue comment 5" "$FAKE/calls" && ! grep -q "issue create" "$FAKE/calls"'

reset no-key
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z | runs
jobs 1 success success success; release v1.0.0-rc.1 ipa
open_issue
report
check "every job passed but no APK was signed: the open issue stays" '[[ ! -s "$FAKE/calls" ]]'

reset timeout
{ run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z; run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; } | runs
jobs 1 success success success; release v1.0.0-rc.1 apk ipa
jobs 2 success success cancelled; release v1.0.0-rc.2 apk
open_issue
report
check "an IPA job that ran out of time (cancelled) counts, and the older green candidate does not close the issue" \
  'grep -q "https://x/i" "$FAKE/calls" && grep -q "v1.0.0-rc.2 was published" "$FAKE/calls" && ! grep -q "issue close" "$FAKE/calls"'

reset unpublished
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z failure | runs
jobs 1 failure skipped failure skipped
report
check "a candidate that published nothing is not called published" 'grep -q "lost a phone app (and published nothing)" "$FAKE/calls" && ! grep -q "was published" "$FAKE/calls"'

reset late-failure
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z failure | runs
jobs 1 failure skipped success failure; release v1.0.0-rc.1 ipa
report
check "a candidate whose Publish failed after its release was out is called published" 'grep -q "v1.0.0-rc.1 was published without" "$FAKE/calls"'

reset green
{ run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z; run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; } | runs
jobs 1 failure skipped success; release v1.0.0-rc.1 ipa
jobs 2 success success success; release v1.0.0-rc.2 apk ipa
open_issue
report
check "a candidate with both apps closes it" 'grep -q "^issue close 5" "$FAKE/calls"'

reset built-not-published
{ run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z failure; run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; } | runs
jobs 1 failure skipped success; release v1.0.0-rc.1 ipa
jobs 2 success success success failure
open_issue "v1.0.0-rc.1 was published without a phone app: https://x/1"
report
check "both apps built but nothing published goes on to the one before it, and says nothing twice" '[[ ! -s "$FAKE/calls" ]] && grep -q "rc.1 .* already" "$FAKE/out"'

reset skipped
{ run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z; run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; } | runs
jobs 1 failure skipped failure; release v1.0.0-rc.1
jobs 2 skipped skipped skipped; release v1.0.0-rc.2
report
check "a candidate that builds no phone app leaves the one before it reported" 'grep -q "v1.0.0-rc.1 was published without" "$FAKE/calls"'

reset cancelled
{ run 2 v1.0.0-rc.2 2026-12-02T00:00:00Z cancelled; run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z; } | runs
jobs 1 failure skipped success; release v1.0.0-rc.1 ipa
jobs 2 success skipped cancelled skipped
report
check "a newer candidate cancelled before it published does not hide the one before it" 'grep -q "^issue create" "$FAKE/calls" && grep -q "v1.0.0-rc.1 was published without" "$FAKE/calls"'
open_issue "v1.0.0-rc.1 was published without a phone app: https://x/1"
: >"$FAKE/calls"
report
check "and that one is not reported twice" '[[ ! -s "$FAKE/calls" ]] && grep -q "rc.1 .* already" "$FAKE/out"'
open_issue "v1.0.0-rc.1 was published without a phone app: https://x/11"
report
check "another run's longer number is not taken for it" 'grep -q "^issue comment 5" "$FAKE/calls"'

reset broke-then-cancelled
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z cancelled | runs
jobs 1 failure skipped success cancelled
report
check "a phone job that failed before its run was cancelled counts" 'grep -q "https://x/a" "$FAKE/calls"'

reset rerun
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z | runs
jobs 1 failure skipped success; release v1.0.0-rc.1 ipa
open_issue "v1.0.0-rc.1 lost a phone app (and published nothing): https://x/1"
report
check "a rerun that published after all is reported again" 'grep -q "^issue comment 5" "$FAKE/calls" && grep -q "was published without" "$FAKE/calls"'

reset half
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z | runs
jobs 1 success success skipped; release v1.0.0-rc.1 apk
open_issue
report
check "one phone app without the other closes nothing" '[[ ! -s "$FAKE/calls" ]]'

reset unreadable
run 1 v1.0.0-rc.1 2026-12-01T00:00:00Z | runs
jobs 1 success success success
touch "$FAKE/down"
open_issue
check "a release that cannot be read fails the job and changes nothing" '! report 2>/dev/null && [[ ! -s "$FAKE/calls" ]]'

reset names
for name in 'Android APK (unsigned, arm64)' 'Android APK signing (' 'iOS IPA (unsigned, arm64)' 'Publish ('; do
  check "release.yml has the job \"$name\"" "grep -qF '    name: $name' '$here/../../.github/workflows/release.yml'"
done
