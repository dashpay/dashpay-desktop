#!/usr/bin/env bash
# Tests of ci/release/stable-gate.sh against a throwaway repository and a fake gh. No network.
#
#   ci/release/stable-gate-test.sh
# shellcheck disable=SC2016 # check() takes expressions as strings
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() {
  if eval "$2"; then echo "ok   $1"; else
    echo "FAIL $1"
    sed 's/^/     | /' "$work/out"
    fail=1
  fi
}

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_COUNT=0
git init -q --bare "$work/origin"
git init -q -b main "$work/repo"
cd "$work/repo"
git config user.name t
git config user.email t@example.invalid
git remote add origin "$work/origin"
mkdir -p docs/release
echo '{"pgp_fingerprint": "A"}' > docs/release/signing-identities.json
save() { git add -A && git "$@"; }
save commit -q -m one
sha=$(git rev-parse HEAD)
git tag v1.0.0-rc.1 "$sha"
git tag v1.0.0 "$sha"
echo more > later && save commit -q -m two
later=$(git rev-parse HEAD)
git tag v1.1.0-rc.1 "$sha"
git tag v1.1.0 "$later"
git checkout -q -b side && echo x > side && save commit -q -m side
git tag v1.2.0
git checkout -q main
git push -q origin main --tags

mkdir "$work/bin"
cat > "$work/bin/gh" <<'FAKE'
#!/usr/bin/env bash
# gh api PATH --jq FILTER, over the JSON files in $F.
path=$2 filter=$4
case "$path" in
  */releases/tags/*) f=release-${path##*/}.json ;;
  */releases/latest) f=latest.json ;;
  */workflows/ci.yml/*) f=ci.json ;;
  */workflows/nightly.yml/*) f=nightly.json ;;
  */actions/runs/*/jobs*) f=${path#*/actions/runs/}; f=jobs-${f%%/*}.json ;;
  */actions/runs/*) f=run.json ;;
  *labels=release-blocker*) f=blocker.json ;;
  *labels=release-hold*) f=hold.json ;;
esac
[[ -f "$F/$f" ]] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
jq -r "$filter" "$F/$f"
FAKE
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" F=$work/f

# jobs ID CONCLUSION: a ci.yml run whose Rust, Playwright and E2E jobs all ended so.
jobs() { jq -n --arg c "$2" '{jobs: ([{name: ("Rust lint (fmt, clippy)", "Regtest suites (T1)"), conclusion: "success"}] + [
  "Rust tests (Linux)", "UI tests (Playwright, axe)", "Tauri E2E (tauri-driver, Linux)" | {name: ., conclusion: $c}])}' > "$F/jobs-$1.json"; }
# newer EVENT CONCLUSION: a newer ci.yml run on the commit, with id 4.
newer() { jq --arg e "$1" --arg c "$2" '.workflow_runs += [{event: $e, status: "completed", conclusion: $c, id: 4, created_at: "2026-01-04T00:00:00Z"}]' \
  "$F/ci.json" > "$F/r" && mv "$F/r" "$F/ci.json"; }
release() { jq -n --argjson h "$2" --argjson pre "${3:-true}" '{prerelease: $pre, draft: false, published_at: ((now - $h * 3600) | floor | todate)}' > "$F/release-$1.json"; }
runs() { jq -n --arg c "$2" '{workflow_runs: [
  {event: "push", status: "completed", conclusion: "failure", id: 1, created_at: "2026-01-01T00:00:00Z"},
  {event: "workflow_dispatch", status: "completed", conclusion: $c, id: 2, created_at: "2026-01-02T00:00:00Z"},
  {event: "pull_request", status: "completed", conclusion: "failure", id: 3, created_at: "2026-01-03T00:00:00Z"}]}' > "$F/$1.json"; }
good() {
  rm -rf "$F"
  mkdir "$F"
  release v1.0.0-rc.1 50
  runs ci success
  jobs 2 success
  runs nightly success
  jq -n --arg s "$sha" '{path: ".github/workflows/release.yml", event: "push", head_branch: "v1.0.0", head_sha: $s, conclusion: "success"}' > "$F/run.json"
  echo '[]' > "$F/blocker.json"
  echo '[]' > "$F/hold.json"
}
gate() { # gate TAG [args]: sets rc
  rc=0
  "$here/stable-gate.sh" --tag "$1" --run-id 7 --repo o/r "${@:2}" > "$work/out" 2>&1 || rc=$?
}
refused() { [[ $rc -ne 0 ]] && grep -q "$1" "$work/out"; }

good; gate v1.0.0
check "a tag whose candidate soaked, with CI and Nightly green and no hold, passes" '[[ $rc -eq 0 ]] && grep -q "may be signed" "$work/out"'
good; GITHUB_STEP_SUMMARY=$work/summary WIN_REF=$later gate v1.0.0 --expedite "Fixes a \`crash\` | on <opening>"
check "the approver's summary names the commit, the candidate, the reason and the Windows signature, with no markup from the reason" \
  '[[ $rc -eq 0 ]] && grep -qF "$sha" "$work/summary" && grep -q "v1.0.0-rc.1, out for 50 h" "$work/summary" && grep -qF "yes: Fixes a crash  on opening" "$work/summary" && grep -q "$later" "$work/summary"'
good; rm "$work/summary"; GITHUB_STEP_SUMMARY=$work/summary WIN_REF="$later"$'\n## Approved' gate v1.0.0
check "a Windows signature that is not a commit is refused, and writes no summary" 'refused "full 40-hex commit" && [[ ! -e "$work/summary" ]]'
good; release v1.0.0-rc.1 47; gate v1.0.0
check "47 hours is not 48" 'refused "needs 48 h"'
gate v1.0.0 --expedite "Fixes a crash when opening the wallet"
check "an expedited release needs only 2 hours, and says why" '[[ $rc -eq 0 ]] && grep -q "expedited: Fixes a crash" "$work/out"'
release v1.0.0-rc.1 1; gate v1.0.0 --expedite "Fixes a crash when opening the wallet"
check "an expedited release still needs its 2 hours" 'refused "needs 2 h"'
good; gate v1.0.0 --expedite "urgent"
check "an expedite reason that says nothing is refused" 'refused "needs a reason"'
good; gate v1.0.0 --expedite ""
check "an empty reason (the workflow's default) is a normal release" '[[ $rc -eq 0 ]] && grep -q "needs 48 h" "$work/out"'
good; rm "$F/release-v1.0.0-rc.1.json"; gate v1.0.0
check "a candidate that was tagged but never published does not count" 'refused "no published candidate"'
good; release v1.0.0-rc.1 50 false; gate v1.0.0
check "a candidate that is not a prerelease does not count" 'refused "no published candidate"'
good; release v1.1.0-rc.1 50; gate v1.1.0
check "a candidate of another commit does not count" 'refused "no published candidate"'
good; gate v1.2.0
check "a tag that is not on main is refused" 'refused "is not on main"'
for wf in ci nightly; do
  good; runs "$wf" failure; gate v1.0.0
  check "a red $wf on the commit is refused" 'refused "$wf.yml is not green"'
  good; echo '{"workflow_runs": []}' > "$F/$wf.json"; gate v1.0.0
  check "no $wf run on the commit is refused" 'refused "newest run that counts: none"'
  good; rm "$F/$wf.json"; gate v1.0.0
  check "a $wf listing that cannot be read is refused" 'refused "cannot list the $wf.yml runs"'
done
good; jobs 2 skipped; gate v1.0.0
check "a small CI run on the commit is no proof, and an older red one shows" 'refused "ci.yml is not green" && grep -q "failure 1" "$work/out"'
good; jobs 2 skipped; jq '.workflow_runs |= map(select(.id != 1))' "$F/ci.json" > "$F/r" && mv "$F/r" "$F/ci.json"; gate v1.0.0
check "a small CI run alone is no proof" 'refused "newest run that counts: none"'
good; runs ci failure; newer schedule success; jobs 4 skipped; gate v1.0.0
check "a scheduled run that ran nothing does not hide a red full run" 'refused "failure 2"'
good; newer push success; jobs 4 skipped; gate v1.0.0
check "a small green run after a full green one passes" '[[ $rc -eq 0 ]]'
good; newer push failure; gate v1.0.0
check "a small red run after a full green one is refused" 'refused "failure 4"'
for job in "Rust tests (Linux)" "UI tests (Playwright, axe)" "Tauri E2E (tauri-driver, Linux)"; do
  good; jq --arg n "$job" '.jobs |= map(select(.name != $n))' "$F/jobs-2.json" > "$F/r" && mv "$F/r" "$F/jobs-2.json"; gate v1.0.0
  check "a green CI run without $job is refused" 'refused "ci.yml is not green"'
done
good; rm "$F/jobs-2.json"; gate v1.0.0
check "a CI run whose jobs cannot be read is refused" 'refused "cannot list the jobs of ci.yml run 2"'
nightly() { jq "$1" "$F/nightly.json" > "$F/r" && mv "$F/r" "$F/nightly.json"; }
good; GITHUB_STEP_SUMMARY=$work/summary2 gate v1.0.0
check "a green nightly after a red one passes, and the red one is named" \
  '[[ $rc -eq 0 ]] && grep -q "not green: 1 (failure)$" "$work/out" && grep -q "| Nightly | earlier nightly runs on this commit that were not green: 1 (failure) |" "$work/summary2"'
good; nightly '.workflow_runs |= map(select(.id != 1))'; GITHUB_STEP_SUMMARY=$work/summary3 gate v1.0.0
check "a green nightly alone says nothing about earlier ones" '[[ $rc -eq 0 ]] && ! grep -q "not green" "$work/out" "$work/summary3" && ! grep -q "| Nightly" "$work/summary3"'
good; nightly '.workflow_runs += [{event: "schedule", status: "in_progress", conclusion: null, id: 6, created_at: "2026-01-01T12:00:00Z"}]'; gate v1.0.0
check "an earlier nightly run under way is named" '[[ $rc -eq 0 ]] && grep -q "not green: 6 (in_progress), 1 (failure)$" "$work/out"'
good; nightly '.workflow_runs += [{event: "schedule", status: "in_progress", conclusion: null, id: 9, created_at: "2026-01-05T00:00:00Z"}]'; gate v1.0.0
check "a newer nightly under way is refused" 'refused "newest run that counts: in_progress null 9"'
skipped_nightly() { good; nightly '.workflow_runs += [{event: "schedule", status: "completed", conclusion: "success", id: 9, created_at: "2026-01-05T00:00:00Z"}]'
  echo '{"jobs":[{"name":"Regtest suites (T1)","conclusion":"skipped"}]}' > "$F/jobs-9.json"; }
skipped_nightly; gate v1.0.0
check "a nightly that skipped its suites passes on the full green one behind it" '[[ $rc -eq 0 ]]'
skipped_nightly; nightly '(.workflow_runs[] | select(.id == 2)).conclusion = "failure"'; gate v1.0.0
check "a nightly that skipped its suites does not hide a full one that a re-run turned red" 'refused "failure 2"'
skipped_nightly; nightly '.workflow_runs |= map(select(.id == 9))'; gate v1.0.0
check "a nightly that skipped its suites is not green by itself" 'refused "nightly.yml is not green on .* (newest run that counts: none)"'
skipped_nightly; rm "$F/jobs-9.json"; gate v1.0.0
check "a nightly whose jobs cannot be read is refused" 'refused "cannot list the jobs of nightly.yml run 9"'
for c in cancelled timed_out; do
  good; runs nightly "$c"; gate v1.0.0
  check "a $c nightly is refused, whatever the reason" 'refused "nightly.yml is not green"'
done
for field in path event head_branch head_sha conclusion; do
  good; jq --arg k "$field" '.[$k] = "other"' "$F/run.json" > "$F/r" && mv "$F/r" "$F/run.json"; gate v1.0.0
  check "a release run with another $field is refused" 'refused "is not the green release.yml run"'
done
good; echo '[{"number": 12}, {"number": 13}]' > "$F/blocker.json"; gate v1.0.0
check "an open release-blocker is refused, and named" 'refused "release-blocker issues: 12 13"'
good; echo '[{"number": 14}]' > "$F/hold.json"; gate v1.0.0
check "an open release-hold is refused" 'refused "release-hold issues: 14"'
good; rm "$F/hold.json"; gate v1.0.0
check "holds that cannot be listed are refused" 'refused "cannot list the open release-hold"'

# --route prerelease: no candidate, everything else, and newer than Latest
latest() { jq -n --arg t "$1" '{tag_name: $t}' > "$F/latest.json"; }
pre() { gate v1.0.0 --route prerelease --sha "${want:-$sha}" "$@"; }
good; rm "$F/release-v1.0.0-rc.1.json"; latest v0.9.10; GITHUB_STEP_SUMMARY=$work/summary4 pre
check "route prerelease: passes without a candidate, and says that the files are not tested yet" \
  '[[ $rc -eq 0 ]] && grep -q "| Tested as | not yet: its own files are" "$work/summary4"'
good; rm "$F/release-v1.0.0-rc.1.json"; pre
check "route prerelease: passes when there is no Latest release yet" '[[ $rc -eq 0 ]]'
for t in v1.0.1 v1.0.10 v2.0.0; do
  good; latest "$t"; pre
  check "route prerelease: a version older than Latest $t is refused" 'refused "is older than the Latest release, $t"'
done
good; latest v1.0.0; pre
check "route prerelease: Latest itself is refused" 'refused "is the Latest release already"'
good; latest nightly; pre
check "route prerelease: a Latest release that is no version is refused" 'refused "not a stable version"'
good; runs ci failure; pre
check "route prerelease: a red CI is refused" 'refused "ci.yml is not green"'
good; runs nightly failure; pre
check "route prerelease: a red nightly is refused" 'refused "nightly.yml is not green"'
good; echo '[{"number": 14}]' > "$F/hold.json"; pre
check "route prerelease: an open release-hold is refused" 'refused "release-hold issues: 14"'
good; pre --expedite "Fixes a crash when opening the wallet"
check "route prerelease: there is no soak to shorten" 'refused "the route prerelease has none"'
good; want=$later pre
check "route prerelease: a tag that names another commit than the approved one is refused" 'refused "names $sha, not $later"'
good; gate v1.0.0 --route prerelease
check "route prerelease: the approved commit is required" 'refused "needs --sha"'
good; gate v1.0.0 --sha "$later"
check "a candidate's tag is compared too when a commit is given" 'refused "names $sha, not $later"'
good; gate v1.0.0 --route latest
check "an unknown route is refused" 'refused "must be candidate or prerelease"'

echo '{"pgp_fingerprint": "B"}' > docs/release/signing-identities.json
save commit -q -m pins
git push -q origin main
good; gate v1.0.0
check "pins on main that differ from the tag's are refused" 'refused "pinned signing identities on main differ"'
for t in v1.0.0-rc.1 1.0.0 v1.0; do
  good; gate "$t"
  check "$t is not a stable tag" 'refused "must be a stable"'
done

exit "$fail"
