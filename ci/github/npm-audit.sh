#!/usr/bin/env bash
# The known faults of the page code's npm packages (npm-audit.yml), as `cargo deny check advisories` has them for Rust.
#
#   npm-audit.sh [DIR]    reads DIR's pnpm-lock.yaml (apps/desktop); needs pnpm, jq and the npm registry, no install
#
# Fails for an advisory from "high" up in a package the app ships, and when the registry gives no answer in three tries:
# that day is unchecked. It only lists milder ones, and those of build tools. An advisory that does not touch this app
# goes into `auditConfig.ignoreGhsas` in pnpm-workspace.yaml, with the reason.
set -euo pipefail
cd "${1:-$(dirname "${BASH_SOURCE[0]}")/../../apps/desktop}"

audit() { # audit [--prod]: the advisories as JSON; pnpm also exits 1 when it found some
  local try out
  for try in 1 2 3; do
    out=$(timeout "${NPM_AUDIT_LIMIT:-60}" pnpm audit --json "$@") || true
    if jq -e '(.advisories | type == "object") and (.metadata.dependencies > 0)' <<<"$out" >/dev/null 2>&1; then
      printf '%s' "$out"
      return
    fi
    [[ $try == 3 ]] || sleep "${NPM_AUDIT_WAIT:-30}"
  done
  echo "The npm registry gave no answer: $(jq -r '.error.message // "not an audit"' <<<"$out" 2>/dev/null || echo "not JSON")" >&2
  return 1
}
list() { # list FILTER: one line for each advisory on stdin. They end up in an issue, so no field brings a line of its own,
  # and names and titles are quoted.
  jq -r "def line: tostring | gsub(\"[\`[:cntrl:]]\"; \" \");
    [.advisories[] | select($1)] | sort_by(.module_name, .url)[]
    | \"- \`\(.module_name | line)\` \([.findings[].version] | unique | join(\", \") | line), \(.severity | line): \`\(.title | line)\` (\(.url | line)), fixed in \(.patched_versions // \"no version\" | line)\""
}

shipped=$(audit --prod)
every=$(audit)
red=$(list '.severity == "high" or .severity == "critical"' <<<"$shipped")
listed=$(list true <<<"$every")
echo "$(jq .metadata.totalDependencies <<<"$every") npm packages, $(jq .metadata.totalDependencies <<<"$shipped") of them shipped."
echo "${listed:-No known faults.}"
if [[ -n $red ]]; then
  printf '\nFrom "high" up, in packages the app ships:\n%s\n' "$red" >&2
  [[ -z ${GITHUB_OUTPUT:-} ]] || printf 'red<<END-OF-LIST\n%s\nEND-OF-LIST\n' "$red" >>"$GITHUB_OUTPUT"
  exit 1
fi
