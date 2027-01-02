#!/usr/bin/env bash
# github.com is GitHub's again: ends the server of start.sh and takes back the hosts entry and the trusted certificate. Does
# nothing where start.sh did nothing, and goes on past a part that fails or that waits for somebody: macOS can ask for a
# password before it changes what it trusts, and nobody is there to type one.
#
#   ci/update-test/stop.sh
set -uo pipefail
work=${RUNNER_TEMP:?}/update-test
[[ -d "$work" ]] || exit 0
sudo=sudo
[[ $EUID -ne 0 ]] || sudo=
# within COMMAND...: macOS has no timeout(1)
within() {
  $sudo perl -e 'alarm shift; exec @ARGV or exit 127' "${DW_STOP_SECONDS:-30}" "$@" < /dev/null ||
    echo "::warning::update-test: not done: $1 $2"
}
$sudo pkill -f '[s]erve-as-latest\.py' || true
grep -v '# update-test$' /etc/hosts > "$work/hosts"
$sudo tee /etc/hosts < "$work/hosts" > /dev/null
if [[ $(uname) == Darwin ]]; then
  within dscacheutil -flushcache
  within killall -HUP mDNSResponder
  [[ ! -e "$work/ca.crt" ]] || within security remove-trusted-cert -d "$work/ca.crt"
  within security delete-certificate -c "DashPay Desktop update test on this machine" /Library/Keychains/System.keychain
else
  $sudo rm -f /usr/local/share/ca-certificates/update-test.crt
  $sudo update-ca-certificates --fresh > /dev/null || true
fi
rm -rf "$work"
echo "github.com is GitHub's again"
