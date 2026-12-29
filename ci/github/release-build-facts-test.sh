#!/usr/bin/env bash
# Tests ci/github/release-build-facts.sh against fake binaries.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

notice=$here/../../apps/desktop/licenses/THIRD-PARTY-LICENSES.txt
cp "$notice" "$work/"

fake() {
  printf '#!/usr/bin/env bash\n[ "$1" = --build-facts ] || exit 9\nprintf %%s %q\n' "$1" > "$work/app"
  chmod +x "$work/app"
}

pass() {
  fake "$1"
  "$here/release-build-facts.sh" "$work/app" 1.0.0-rc.16 > /dev/null 2>&1 || { echo "expected a pass: $1" >&2; exit 1; }
}

fail() {
  fake "$1"
  if "$here/release-build-facts.sh" "$work/app" 1.0.0-rc.16 > /dev/null 2>&1; then
    echo "expected a failure: $1" >&2
    exit 1
  fi
}

on='"shieldedSpends":{"mainnet":true,"testnet":true,"regtest":false,"devnet":false}'
pass "{\"buildVersion\":\"1.0.0-rc.16\",$on}"
fail "{\"buildVersion\":\"1.0.0-rc.15\",$on}"
fail '{"buildVersion":"1.0.0-rc.16","shieldedSpends":{"mainnet":false,"testnet":true}}'
fail '{"buildVersion":"1.0.0-rc.16","shieldedSpends":{"mainnet":true,"testnet":false}}'
fail '{"buildVersion":"1.0.0-rc.16","shieldedSpends":{"mainnet":"true","testnet":true}}'
fail '{"buildVersion":"1.0.0-rc.16","shieldedSpends":{"testnet":true}}'
fail '{"buildVersion":"1.0.0-rc.16"}'
fail 'not json'

printf '#!/usr/bin/env bash\nexit 2\n' > "$work/app"
if "$here/release-build-facts.sh" "$work/app" 1.0.0-rc.16 > /dev/null 2>&1; then
  echo "expected a failure: a binary that does not answer" >&2
  exit 1
fi

good="{\"buildVersion\":\"1.0.0-rc.16\",$on}"
rm "$work/THIRD-PARTY-LICENSES.txt"
fail "$good"
echo "another notice" > "$work/THIRD-PARTY-LICENSES.txt"
fail "$good"

echo "release-build-facts: ok"
