#!/usr/bin/env bash
# phone-ui.yml: the phone layout's Playwright suite, then the tests that failed once more, one at a time.
#
#   scripts/phone-suite.sh [playwright test arguments]
#
# Many of these tests count painted frames, and a runner busy with four browsers skips some, WebKit's most of all. A
# test that passes on its own lets the run pass, with a warning; one that fails again fails it. Nothing is run again when
# the run was interrupted, reported an error outside a test, or failed more than 25 tests.
set -euo pipefail
cd "$(dirname "$0")/.."

suite=(pnpm exec playwright test -c playwright.mobile.config.ts)
last=test-results-mobile/.last-run.json
report=$(mktemp)
trap 'rm -f "$report"' EXIT
rm -f "$last"
rc=0
PLAYWRIGHT_JSON_OUTPUT_FILE=$report "${suite[@]}" "$@" --reporter=list,json || rc=$?
((rc == 1)) && [[ -s "$last" && -s "$report" ]] || exit "$rc"
errors=$(node -p 'JSON.parse(fs.readFileSync(process.argv[1], "utf8")).errors.length' "$report")
((errors == 0)) || { echo "phone-suite: $errors error(s) outside a test; not run again"; exit "$rc"; }
failed=$(node -p 'JSON.parse(fs.readFileSync(process.argv[1], "utf8")).failedTests.length' "$last")
((failed > 0 && failed <= 25)) || exit "$rc"

projects=()
for arg in "$@"; do [[ "$arg" != --project=* ]] || projects+=("$arg"); done
echo "phone-suite: $failed failed; again, one at a time"
# Its own output folder: the first run's traces of what failed stay.
"${suite[@]}" ${projects[@]+"${projects[@]}"} --last-failed --last-failed-file="$last" --workers=1 --output=test-results-mobile/again
echo "::warning::phone-suite: $failed test(s) failed beside others and passed alone; the first run's list names them"
