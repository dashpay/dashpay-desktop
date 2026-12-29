#!/usr/bin/env bash
# github.com is GitHub's again: ends the server of start.sh and takes back the hosts entry and the trusted certificate. Does
# nothing where start.sh did nothing, and goes on past a part that fails.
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
$sudo pkill -f '[s]erve-as-latest\.py' || true
grep -v '# update-test$' /etc/hosts > "$work/hosts"
$sudo tee /etc/hosts < "$work/hosts" > /dev/null
if [[ $(uname) == Darwin ]]; then
  $sudo dscacheutil -flushcache
  $sudo killall -HUP mDNSResponder || true
  [[ ! -e "$work/ca.crt" ]] || $sudo security remove-trusted-cert -d "$work/ca.crt" || true
  $sudo security delete-certificate -c "DashPay Desktop update test on this machine" /Library/Keychains/System.keychain || true
else
  $sudo rm -f /usr/local/share/ca-certificates/update-test.crt
  $sudo update-ca-certificates --fresh > /dev/null || true
fi
rm -rf "$work"
echo "github.com is GitHub's again"
