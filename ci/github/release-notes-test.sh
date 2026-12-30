#!/usr/bin/env bash
# Checks every docs/release/*-notes.md, the body of a GitHub release: its size, how a stable release shows it and the
# layout of the page. It reads those files and release-publish.sh, and needs neither a network nor the signing tools.
# notes.yml runs it when a pull request changes a notes file, and release-publish-test.sh runs it with the release scripts.
#
#   ci/github/release-notes-test.sh                  the checks
#   ci/github/release-notes-test.sh cap              prints the most characters a notes file may have
#   ci/github/release-notes-test.sh layout FILE...   checks only the layout of other release bodies
# shellcheck disable=SC2016,SC2034 # check() takes expressions as strings
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
notes_cap=121000

# --- the layout of a release page (CHECKLIST.md §3): GitHub shows every line break of a body, and Markdown in a <details>
# section only between blank lines. The notes up to 1.0.0 are older than this rule.
layout() { # layout FILE: prints each line of a release body that breaks the rule, fails when there is one
  python3 -I - "$1" <<'PY'
import re, sys

text = re.sub(r"<!--.*?-->", lambda m: "\n" * m.group().count("\n"), open(sys.argv[1], encoding="utf-8").read(), flags=re.S)
lines = text.split("\n") + [""]
own_line = re.compile(r"\s*([-*+] |\d+[.)] |#{1,6} |\||<|```|~~~)")
source = open(sys.argv[1], encoding="utf-8").read().split("\n") + [""]
bad, fence, before = [], False, ""
for n, line in enumerate(lines[:-1], 1):
    if line.lstrip("> \t").startswith(("```", "~~~")):
        fence, before = not fence, ""
        continue
    if fence:
        continue
    if "</summary>" in line and source[n].strip():
        bad.append(f"line {n}: no blank line after </summary>")
    if line.strip() == "</details>" and lines[n - 2].strip():
        bad.append(f"line {n}: no blank line before </details>")
    prose = re.sub(r"^\s*>\s?", "", line)
    if prose.strip() and before and not own_line.match(prose):
        bad.append(f"line {n}: continues the line above: {prose.strip()[:60]}")
    before = "" if re.match(r"\s*(#{1,6} |\||<|\[!)", prose) else prose.strip()
print("\n".join(bad))
sys.exit(bool(bad))
PY
}

case ${1:-} in
  '') ;;
  cap) echo "$notes_cap"; exit ;;
  layout)
    shift; rc=0
    for file in "$@"; do layout "$file" || rc=1; done
    exit "$rc" ;;
  *) sed -n '2,8p' "$0" >&2; exit 2 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi; }

# --- the size: GitHub refuses a release body over 125,000 characters, and a build adds its own sections to the notes
# (release-publish-test.sh measures them against this cap).
for notes_file in "$here/../../docs/release/"*-notes.md; do
  nc=$(python3 -I -c 'import sys; print(len(open(sys.argv[1], encoding="utf-8", newline="").read()))' "$notes_file")
  check "docs/release/${notes_file##*/} is $nc characters, at most $notes_cap" '(( nc <= notes_cap ))'
  if (( nc > notes_cap )); then
    echo "     docs/release/${notes_file##*/} is $nc characters. GitHub refuses a release body over 125000, and a candidate's" \
      "body has more than the notes: keep the file at $notes_cap or less by moving older entries to another file (as" \
      "docs/release/1.0.0-rc-fixes.md) linked by its full URL." >&2
  fi
done

# --- stable_notes: one notes file, a candidate's wording and a stable release's
sn() { # sn FILE: stable_notes from release-publish.sh, alone; output in $work/sn.out, sets $sn_rc
  sn_rc=0
  bash -c "$(sed -n '/^stable_notes() {$/,/^}$/p' "$here/release-publish.sh"); stable_notes \"\$1\"" _ "$1" > "$work/sn.out" 2> "$work/sn.err" || sn_rc=$?
}
printf '%s\n' 'both' '<!-- candidate -->' 'rc only <!-- why -->' '<!-- /candidate -->' '<!-- stable' 'stable only' '/stable -->' 'end' > "$work/sn.md"
sn "$work/sn.md"
check "stable notes: candidate blocks go, stable blocks show, the rest stays" \
  '[[ $sn_rc -eq 0 && "$(cat "$work/sn.out")" == "both"$'"'\\n'"'"stable only"$'"'\\n'"'"end" ]]'
for broken in '<!-- candidate -->' '<!-- stable' '<!-- /candidate -->' '/stable -->' $'<!-- candidate -->\n<!-- stable\n/stable -->\n<!-- /candidate -->'; do
  printf 'a\n%s\nb\n' "$broken" > "$work/sn.md"
  sn "$work/sn.md"
  check "stable notes: refuses unbalanced or nested markers (${broken%%$'\n'*})" '[[ $sn_rc -ne 0 && -s "$work/sn.err" ]]'
done
for notes_file in "$here/../../docs/release/"[0-9]*-notes.md; do
  sn "$notes_file"
  check "stable notes: ${notes_file##*/} renders for a stable release, with no marker left" \
    '[[ $sn_rc -eq 0 && -s "$work/sn.out" ]] && ! grep -qE "^(<!-- /?candidate -->|<!-- stable|/stable -->)$" "$work/sn.out"'
done
for notes_file in "$here/../../docs/release/"[0-9]*-notes.md; do
  case "${notes_file##*/}" in 0.*-notes.md | 1.0.0-notes.md) continue ;; esac
  sn "$notes_file"
  check "layout: ${notes_file##*/} has no wrapped text and blank lines inside each <details>, for a candidate and a stable release" \
    'layout "$notes_file" >&2 && layout "$work/sn.out" >&2'
done
printf '%s\n' '1) one' '2) two' '' '~~~' 'a' 'b' '~~~' '' '> ```' '> a' '> b' '> ```' '' $'\t```' $'\ta' $'\tb' $'\t```' > "$work/fences.md"
check "layout: takes numbered lists and fenced code, also quoted or indented" 'layout "$work/fences.md" >&2'
printf '%s\n' '- one' '  two' > "$work/wrapped.md"
printf '%s\n' '> [!NOTE]' '> one' '> two' > "$work/quoted.md"
printf '%s\n' '<details>' '<summary>a</summary>' '- one' '' '</details>' > "$work/tight.md"
printf '%s\n' '<details>' '<summary>a</summary>' '' '- one' '</details>' > "$work/tight-end.md"
printf '%s\n' '<details>' '<summary>a</summary>' '<!-- candidate -->' '- one' '' '</details>' > "$work/tight-marker.md"
for broken in wrapped quoted tight tight-end tight-marker; do
  check "layout: refuses a $broken body" '! layout "$work/$broken.md" > /dev/null'
done
sn "$here/../../docs/release/1.0.0-notes.md"
check "stable notes: 1.0.0 says that its installer and checksums are signed, and nothing about unsigned ones or phone builds" \
  'grep -q "It is signed by Dash Core Group" "$work/sn.out" && grep -q "SHA256SUMS.asc. is signed with the stable release key" "$work/sn.out" && ! sed "/^<!--\$/,/^-->\$/d" "$work/sn.out" | grep -qE "installer is unsigned|not code-signed|isn.t signed|Android test builds"'
check "stable notes: the fingerprint in the 1.0.0 notes is the pinned release key's" \
  'grep -oE "ECD4 [0-9A-F ]+" "$work/sn.out" | head -1 | tr -d " " | grep -qx "$(jq -r .pgp_fingerprint "$here/../../docs/release/signing-identities.json")"'

exit "$fail"
