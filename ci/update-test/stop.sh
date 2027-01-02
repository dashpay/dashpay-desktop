#!/usr/bin/env bash
# github.com is GitHub's again: ends the server of start.sh and takes back the hosts entry and the trusted certificate. Does
# nothing where start.sh did nothing, and goes on past a part that fails or that waits for somebody who isn't there.
#
#   ci/update-test/stop.sh
set -uo pipefail
work=${RUNNER_TEMP:?}/update-test
[[ -d "$work" ]] || exit 0
sudo=sudo
[[ $EUID -ne 0 ]] || sudo=
if [[ $(uname) == MINGW* ]]; then
  hosts=$(cygpath -u "$SYSTEMROOT")/System32/drivers/etc/hosts
  powershell.exe -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { \$_.CommandLine -like '*serve-as-latest.py*' -and \$_.Name -like 'python*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force }; Get-ChildItem Cert:\\LocalMachine\\Root | Where-Object { \$_.Subject -like '*DashPay Desktop update test*' } | Remove-Item" || true
  grep -v '# update-test' "$hosts" > "$work/hosts"
  cat "$work/hosts" > "$hosts"
  ipconfig.exe //flushdns > /dev/null || true
  rm -rf "$work"
  echo "github.com is GitHub's again"
  exit 0
fi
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
  # Without `security remove-trusted-cert`, which waits for an answer on a runner. Nobody has the authority's key any more.
  within security delete-certificate -c "DashPay Desktop update test on this machine" /Library/Keychains/System.keychain
else
  $sudo rm -f /usr/local/share/ca-certificates/update-test.crt
  $sudo update-ca-certificates --fresh > /dev/null || true
fi
rm -rf "$work"
echo "github.com is GitHub's again"
