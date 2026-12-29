#!/usr/bin/env bash
# GitHub Actions (release.yml): checks what a built app says about itself (`--build-facts`), so a
# release whose engine would hold mainnet or testnet Shielded spends off (`spendsAvailable` false,
# #1951) or carries another run's version never publishes.
#
#   ci/github/release-build-facts.sh <dashpay-desktop binary> <expected version>
#
# Fails when the binary does not answer, its buildVersion is not <expected version>, or
# shieldedSpends.mainnet or shieldedSpends.testnet is not true, or when the app does not ship the
# third-party license notice beside it (third-party-licenses.py).
set -euo pipefail

bin=${1:?usage: release-build-facts.sh <binary> <expected version>}
expected=${2:?usage: release-build-facts.sh <binary> <expected version>}

facts=$("$bin" --build-facts) || { echo "::error::$bin --build-facts failed" >&2; exit 1; }
echo "build facts: $facts"
python3 -I -c '
import json, sys
facts, expected = json.loads(sys.argv[1]), sys.argv[2]
problems = []
if facts.get("buildVersion") != expected:
    problems.append("buildVersion is %r, not %r" % (facts.get("buildVersion"), expected))
spends = facts.get("shieldedSpends") or {}
for network in ("mainnet", "testnet"):
    if spends.get(network) is not True:
        problems.append("Shielded spends are off on %s (spendsAvailable would be false)" % network)
for p in problems:
    print("::error::" + p, file=sys.stderr)
sys.exit(1 if problems else 0)
' "$facts" "$expected"
python3 -I "$(dirname "${BASH_SOURCE[0]}")/third-party-licenses.py" "$expected" "$bin"
