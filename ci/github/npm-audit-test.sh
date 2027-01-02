#!/usr/bin/env bash
# Tests npm-audit.sh with a stand-in for pnpm.
set -euo pipefail
script=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/npm-audit.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
cat > "$work/bin/pnpm" <<'EOF'
#!/usr/bin/env bash
# `audit --json [--prod]` answers with $FAKE/prod.json or $FAKE/all.json, after $FAKE/down answers that are none.
# With FAKE_HANGS it never answers.
[[ "$1 $2" == "audit --json" ]] || exit 2
echo x >> "$FAKE/calls"
[[ -z ${FAKE_HANGS:-} ]] || exec sleep 60
if (($(wc -l < "$FAKE/calls") <= $(cat "$FAKE/down"))); then echo '{"error":{"message":"registry is down"}}'; exit 1; fi
file=$FAKE/all.json
[[ ${3:-} != --prod ]] || file=$FAKE/prod.json
cat "$file"
[[ $(jq '.advisories | length' "$file") == 0 ]]
EOF
chmod +x "$work/bin/pnpm"
export PATH="$work/bin:$PATH" FAKE=$work NPM_AUDIT_WAIT=0 GITHUB_OUTPUT=$work/output

advisory() { # advisory NAME SEVERITY
  jq -nc --arg n "$1" --arg s "$2" '{module_name: $n, severity: $s, title: "a `fault`\nof @\($n)", url: "https://example.org/\($n)\($ENV.TAIL // "")", patched_versions: ">=2\($ENV.TAIL // "")",
    findings: [{version: "1.0.0"}, {version: "1.0.0"}]}'
}
audit() { jq -sc --argjson n "${packages:-5}" '{advisories: (to_entries | map({key: "\(.key)", value}) | from_entries), metadata: {dependencies: $n, totalDependencies: $n}}'; }
run() { # run SHIPPED BUILD DOWN: advisories as "name severity" lines
  local name severity
  : > "$work/calls"; : > "$work/output"; echo "$3" > "$work/down"
  while read -r name severity; do [[ -z $name ]] || advisory "$name" "$severity"; done <<<"$1" > "$work/shipped"
  { cat "$work/shipped"; while read -r name severity; do [[ -z $name ]] || advisory "$name" "$severity"; done <<<"$2"; } | audit > "$work/all.json"
  audit < "$work/shipped" > "$work/prod.json"
  rc=0; out=$("$script" "$work" 2>&1) || rc=$?
}
has() { grep -cF -- "$1" <<<"$out" || true; }
check() { if [[ $2 == "$3" ]]; then echo "ok: $1"; else echo "FAIL: $1: got '$2', not '$3'"; echo "$out"; exit 1; fi; }

run "" "" 0
check "nothing known" "$rc $(has 'No known faults.')" "0 1"
run $'a moderate\nb low' "c critical" 0
# shellcheck disable=SC2016 # the backticks are what it prints
check "milder ones, and a build tool's critical one, are only listed" "$rc $(has '`a` 1.0.0, moderate') $(has '`b` 1.0.0, low') $(has '`c` 1.0.0, critical') $(wc -c < "$work/output")" "0 1 1 1 0"
for severity in high critical; do
  run $'a moderate\nb '"$severity" "c high" 0
  check "a shipped package's $severity one fails" "$rc $(grep -c '^- ' "$work/output") $(grep -c "^- \`b\` 1.0.0, $severity: \`a  fault  of @b\` (https://example.org/b), fixed in >=2$" "$work/output")" "1 1 1"
done
TAIL=$'\r\nEND-OF-LIST\n`x' run "b high" "" 0
check "an address or a version with line breaks stays on its line" "$rc $(grep -c '^- ' "$work/output") $(grep -c '^END-OF-LIST' "$work/output") $(wc -l < "$work/output")" "1 1 1 3"
run "" "" 2
check "the registry answers on the third try" "$rc $(wc -l < "$work/calls")" "0 4"
run "" "" 3
check "no answer in three tries fails" "$rc $(has 'registry is down') $(wc -c < "$work/output")" "1 1 0"
FAKE_HANGS=1 NPM_AUDIT_LIMIT=0.2 run "" "" 0
check "a registry that never answers fails too" "$rc $(wc -l < "$work/calls") $(has 'gave no answer')" "1 3 1"
packages=0 run "" "" 0
check "an audit of no package is no answer" "$rc" "1"
