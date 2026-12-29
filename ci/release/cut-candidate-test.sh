#!/usr/bin/env bash
# Tests ci/release/cut-candidate.sh against a scratch remote and a stand-in for gh.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export FAKE=$work
fail=0

mkdir "$work/bin"
cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
filter=; prev=; all=$*
for a in "$@"; do [[ $prev != --jq ]] || filter=$a; prev=$a; done
case "$*" in
  *release.yml/runs*) jq -r "$filter" "$FAKE/release" ;;
  *ci.yml/runs*)
    since=${all#*created=%3E%3D}
    jq --arg since "${since%%&*}" '.workflow_runs |= map(select(.created_at >= $since))' "$FAKE/ci" | jq -r "$filter" ;;
  *actions/runs/*/jobs*) id=${all#*actions/runs/}; jq -r "$filter" "$FAKE/jobs-${id%%/*}" ;;
  *labels=release-hold*) jq -r "$filter" "$FAKE/hold" ;;
  "issue list"*) if [[ -n $filter ]]; then jq -r "$filter" "$FAKE/issues"; else cat "$FAKE/issues"; fi ;;
  "issue create"* | "issue comment"* | "issue close"*)
    echo "$*" >> "$FAKE/wrote"
    case $2 in
      create) jq --arg t "$4" --arg b "$8" '. + [{number: 7, title: $t, body: $b, comments: []}]' "$FAKE/issues" ;;
      comment) jq --arg b "$5" '.[0].comments += [{body: $b}]' "$FAKE/issues" ;;
      close) echo '[]' ;;
    esac > "$FAKE/issues.new"
    mv "$FAKE/issues.new" "$FAKE/issues" ;;
  *) echo "unexpected: gh $*" >&2; exit 1 ;;
esac
GH
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH"

git init -q --bare -b main "$work/remote.git"
git init -q -b main "$work/clone"
cd "$work/clone"
git remote add origin "$work/remote.git"
git config user.name t
git config user.email t@example.com
conf=rust/crates/dw-app/tauri.conf.json
mkdir -p "$(dirname "$conf")" docs
version() { printf '{\n  "version": "%s",\n}\n' "$1" > "$conf"; }
commit() { # commit <file>: one more commit on main; prints it
  echo "$RANDOM$RANDOM" >> "$1"
  git add "$1" "$conf"
  GIT_COMMITTER_DATE="2026-01-01T01:00:00Z" git commit -q -m "$1"
  git push -q origin main
  git rev-parse HEAD
}
at() { date -u -d "2026-01-$1" +%s; }
tag() { GIT_COMMITTER_DATE="$(at "$3") +0000" git tag -a "$1" "$2" -m x; git push -q origin "$1"; }

version 1.0.1
a=$(commit code); tag v1.0.1-rc.9 "$a" "01 03:00"
b=$(commit code); c=$(commit code); d=$(commit code)

release() { jq -n --arg s "$1" --arg c "$2" '{workflow_runs: [{status: $s, conclusion: $c, html_url: "https://run"}]}' > "$work/release"; }
ci() { # ci <sha>:<full|small>...: the green CI runs on main, all started before the first candidate was tagged
  local id=0 r suite; local -a rows=()
  for r in "$@"; do
    id=$((id + 1)); rows+=("{\"head_sha\":\"${r%:*}\",\"id\":$id,\"event\":\"${event:-push}\",\"head_repository\":{\"full_name\":\"${from:-dashpay/dashpay-desktop}\"},\"created_at\":\"2026-01-01T02:00:00Z\"}")
    suite=skipped; [[ ${r#*:} != full ]] || suite=success
    echo "{\"jobs\":[{\"name\":\"Rust tests (Linux)\",\"conclusion\":\"$suite\"}]}" > "$work/jobs-$id"
  done
  (IFS=,; echo "{\"workflow_runs\":[${rows[*]-}]}") > "$work/ci"
}
no_issue() { echo '[]' > "$work/issues"; }
cut_at() { : > "$work/wrote"; NOW=$(at "$1") "$here/cut-candidate.sh" "${@:2}" > "$work/out" 2>&1 || echo "exit $?" >> "$work/out"; }
has() { git ls-remote --exit-code origin "refs/tags/$1" > /dev/null; }
at_commit() { [[ $(git ls-remote origin "refs/tags/$1^{}" | cut -f1) == "$2" ]]; }
check() { if eval "$2"; then echo "ok: $1"; else echo "FAIL: $1"; sed 's/^/  /' "$work/out" "$work/wrote"; fail=1; fi; }
says() { grep -qF -- "$1" "$work/out"; }
wrote() { grep -qF -- "$1" "$work/wrote"; }

no_issue; echo '[]' > "$work/hold"; release completed success; ci "$d:small" "$c:full" "$b:full"
cut_at "02 02:00"
check "before the day begins the last candidate still counts" 'says "v1.0.1-rc.9 is today" && ! has v1.0.1-rc.10'
cut_at "02 02:35" --dry-run
check "a dry run names the tag and pushes nothing" 'says "would tag v1.0.1-rc.10 at $c" && ! has v1.0.1-rc.10'
echo '[{"number":5},{"number":6}]' > "$work/hold"; cut_at "02 20:35"
check "an open release-hold issue pauses candidates, and the log names it" 'says "release-hold: #5, #6" && ! has v1.0.1-rc.10 && [[ ! -s $work/wrote ]]'
echo '[]' > "$work/hold"; release in_progress ""; cut_at "02 02:35"
check "an unfinished Release run of the last candidate is waited for" 'says "has not finished" && ! has v1.0.1-rc.10'
cut_at "02 03:05"
check "one that hangs for a day is reported" 'wrote "The Release run of v1.0.1-rc.9 has not finished after a day" && ! has v1.0.1-rc.10'
no_issue; echo '{"workflow_runs":[]}' > "$work/release"; cut_at "02 03:05"
check "so is a tag that started no run" 'wrote "no run was started for the tag" && ! has v1.0.1-rc.10'
no_issue; release completed success; from=else/where ci "$d:full"; cut_at "02 02:35"
check "a run of another repository does not count" 'says "no commit after" && ! has v1.0.1-rc.10'
event=pull_request ci "$d:full"; cut_at "02 02:35"
check "nor does a pull request's" 'says "no commit after" && ! has v1.0.1-rc.10'
ci "$d:small"; cut_at "02 02:35"
check "the small suite is not enough, and an early miss is not reported" 'says "no commit after" && ! has v1.0.1-rc.10 && [[ ! -s $work/wrote ]]'
cut_at "02 14:35"
check "after half a day without a commit an issue says so" 'wrote "issue create" && wrote "No candidate for 2026-01-02"'
cut_at "02 15:35"
check "an hour later the issue stays as it is" '[[ ! -s $work/wrote ]]'
release completed failure; cut_at "02 16:35"
check "a failed Release run is reported on the open issue, and nothing twice" '! wrote "No candidate for" && wrote "issue comment 7" && wrote "The Release run of v1.0.1-rc.9 ended with \"failure\""'
ci "$d:small" "$c:full" "$b:full"
git remote set-url --push origin "$work/nowhere"; cut_at "02 16:50"
check "a tag that cannot be pushed is reported" 'wrote "v1.0.1-rc.10 could not be tagged" && says "exit 1" && ! has v1.0.1-rc.10'
git remote set-url --push origin "$work/remote.git"; cut_at "02 17:35"
check "the newest commit with the full suite gets the next number, also after a failed candidate" 'at_commit v1.0.1-rc.10 "$c"'

# The candidate just cut carries today's date; from here on its tag has the test's.
git tag -d v1.0.1-rc.10 > /dev/null; git push -q origin :refs/tags/v1.0.1-rc.10; tag v1.0.1-rc.10 "$c" "02 15:35"
release completed success; ci "$d:full"; cut_at "02 20:00"
check "one candidate a day, and a published one closes the issue" 'wrote "issue close 7" && says "v1.0.1-rc.10 is today" && ! has v1.0.1-rc.11'

no_issue; tag v1.0.1-rc.11 "$d" "03 02:35"
e=$(commit docs/a.md); ci "$e:full"; cut_at "04 02:35"
check "documentation alone makes no candidate" 'says "only documentation changed" && ! has v1.0.1-rc.12'
ci; cut_at "04 20:00"
check "and is not reported" 'says "no commit after" && [[ ! -s $work/wrote ]]'

f=$(commit code); ci "$e:full"; cut_at "04 20:00"
check "newer code without a green run is reported, though a documentation commit has one" 'wrote "No candidate for 2026-01-04: only documentation changed"'
no_issue; tag v1.0.1 "$d" "04 03:00"; ci "$f:full"; cut_at "05 02:35"
check "a released version gets no more candidates, and the issue asks for the bump" 'wrote "main is still 1.0.1, which is released" && ! has v1.0.1-rc.12'
cut_at "05 03:35"
check "once" '[[ ! -s $work/wrote ]]'
version 1.0.2; g=$(commit code); no_issue; cut_at "05 04:35"
check "a bump whose CI has not finished is not asked for again" 'says "no commit with main" && [[ ! -s $work/wrote ]]'
cut_at "05 20:00"
check "until it is late" 'wrote "No candidate for 2026-01-05: no commit with main"'
ci "$g:full" "$f:full"; cut_at "05 20:35"
check "the first candidate of the next version is rc.1" 'at_commit v1.0.2-rc.1 "$g"'

git push -q origin :refs/tags/v1.0.2-rc.1; tag v1.0.2-rc.998 "$g" "06 02:35"; h=$(commit code); no_issue; ci "$h:full"; cut_at "07 02:35"
check "no candidate past rc.998, which phone builds refuse" 'wrote "1.0.2 already has rc.998" && ! has v1.0.2-rc.999'

exit $fail
