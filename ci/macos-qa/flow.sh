#!/usr/bin/env bash
# Regression QA of an installed release on testnet, macOS (GitHub-hosted runner only; never on a
# developer's Mac). Starts the installed .app's binary and drives it through the Accessibility API
# (ax.swift). Steps run in order; a step whose prerequisite failed is skipped, and the others still run.
#
#   ci/macos-qa/flow.sh APP OUT
#
# DW_QA_THEME (light or dark), DW_QA_ONLY (a regex of step names to run), DW_QA_UPDATE_TO with
# DW_QA_UPDATE_INSTALL=1 (install that newer version in the app after the update check), and
# DW_QA_SYNC_S (how long to wait for sync). TAG and EXPECTED_SHA (the workflow's) are the release the
# About step expects.
#
# Writes OUT/NN-<step>.png, OUT/ax-<step>.txt (the window tree, phrase-like text redacted),
# OUT/step-<step>.log, OUT/app.log (DW_LOG=info), OUT/steps.tsv and OUT/summary.md. Recovery
# phrase screens are never captured: the app also hides its window from capture while one is open.
set -uo pipefail

app="$1"
out="$2"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
mkdir -p "$out"
bin="${RUNNER_TEMP:-$out}/macos-qa-bin"
mkdir -p "$bin"
swiftc -O -o "$bin/ax" "$here/ax.swift" || exit 1
swiftc -O -o "$bin/window-id" "$here/../github/macos-window-id.swift" || exit 1
ax="$bin/ax"
sync_s="${DW_QA_SYNC_S:-1500}"
fixture="$here/../rc-smoke/testnet-restore.json"

phrase=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["phrase"])' "$fixture")
height=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["scanHeight"])' "$fixture")
pass="qa ${GITHUB_RUN_ID:-local} pass!"

echo "accessibility trusted: $("$ax" trusted)"
sw_vers | tee "$out/macos.txt"

exe_name=$(defaults read "$app/Contents/Info.plist" CFBundleExecutable)
# The app's crash reports (dashpay-desktop-<date>.ips), to tell a new one from an older one.
crash_reports() { ls "$HOME/Library/Logs/DiagnosticReports" /Library/Logs/DiagnosticReports 2>/dev/null | grep -i -E "^(dashpay|${exe_name})" | sort -u; }
crash_reports >"$out/.crashes-before"

data="${RUNNER_TEMP:-$out}/dw-qa-data"
rm -rf "$data"; mkdir -m 700 -p "$data"
exe="$app/Contents/MacOS/$exe_name"
DW_LOG=info "$exe" --datadir "$data" --network testnet --window-size 1280x860 --theme "${DW_QA_THEME:-light}" >"$out/app.log" 2>&1 &
pid=$!
echo "launched $exe (pid $pid)"

: >"$out/steps.tsv"
# Bash 3.2 (macOS): no associative arrays; each step's result is a file.
mkdir -p "$out/.result"
result_of() { cat "$out/.result/$1" 2>/dev/null; }
shot() {
  local n; n=$(( $(cat "$out/.n" 2>/dev/null || echo 0) + 1 )); echo "$n" >"$out/.n"
  local f; f="$out/$(printf '%02d' "$n")-$1.png"
  local w; [[ "${2:-}" == screen ]] || w=$("$bin/window-id" "$pid" 2>/dev/null || true)
  if [[ -n "${w:-}" ]] && screencapture -x -o -l "$w" "$f" 2>/dev/null; then :; else screencapture -x "$f" || true; fi
  basename "$f"
}
alive() { kill -0 "$pid" 2>/dev/null || { echo "the app exited"; return 1; }; }
# step NAME NEEDS FUNCTION: runs FUNCTION unless a step in NEEDS (comma-separated) did not pass.
# The function's last output line is the detail.
step() {
  local name="$1" needs="$2"; shift 2
  local IFS=','
  for need in $needs; do
    [[ -z "$need" || "$(result_of "$need")" == PASS ]] && continue
    echo SKIP >"$out/.result/$name"
    printf '%s\tSKIP\t0\tneeds %s\t\n' "$name" "$need" >>"$out/steps.tsv"
    echo "SKIP $name: needs $need"
    return 1
  done
  unset IFS
  # first-launch and still-running always run; a step's prerequisites must be in DW_QA_ONLY too.
  if [[ -n "${DW_QA_ONLY:-}" && $name != first-launch && $name != still-running && ! "$name" =~ ^(${DW_QA_ONLY})$ ]]; then
    echo SKIP >"$out/.result/$name"
    printf '%s\tSKIP\t0\tnot in this run\t\n' "$name" >>"$out/steps.tsv"
    return 1
  fi
  local t0=$SECONDS log="$out/step-$name.log" r=PASS
  echo "::group::$name"
  if "$@" >"$log" 2>&1 && alive >>"$log"; then :; else r=FAIL; fi
  cat "$log"; echo "::endgroup::"
  local s; s=$(shot "$name$([[ $r == FAIL ]] && echo -failed)")
  "$ax" dump "$pid" "$out/ax-$name.txt" >/dev/null 2>&1 || true
  echo "$r" >"$out/.result/$name"
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$r" "$((SECONDS - t0))" "$(tail -n 2 "$log" | tr '\t\n' '  ')" "$s" >>"$out/steps.tsv"
  echo "$r $name: $(tail -n 1 "$log")"
  [[ $r == PASS ]]
}
home() {
  "$ax" key "$pid" 53 >/dev/null 2>&1; sleep 0.5
  "$ax" press "$pid" '^Home$' 30 >/dev/null || return 1
  "$ax" wait "$pid" '^Receive$' 60 >/dev/null
}
settings_tab() {
  "$ax" press "$pid" '^Settings$' 30 >/dev/null || return 1
  "$ax" press "$pid" "^$1\$" 30 >/dev/null
}
system_prompts() {
  "$ax" syswindows "$pid" | grep -i -E 'coreautha|SecurityAgent|LocalAuthentication|UserNotificationCenter|universalAccessAuthWarn|loginwindow' || true
}

# ------------------------------------------------------------------------------------------ steps
first_launch() {
  for _ in $(seq 180); do [[ -n "$("$bin/window-id" "$pid" 2>/dev/null)" ]] && break; alive || return 1; sleep 1; done
  "$bin/window-id" "$pid" >/dev/null || { echo "no window after 180 s"; return 1; }
  "$ax" wait "$pid" '^(DashPay Desktop is an early release|Welcome to DashPay Desktop)$' 120 || return 1
  echo "window $("$bin/window-id" "$pid"); first screen up"
}
welcome() {
  if "$ax" wait "$pid" '^DashPay Desktop is an early release$' 3 >/dev/null 2>&1; then "$ax" press "$pid" '^I understand$' 30 || return 1; fi
  "$ax" wait "$pid" '^Create a new wallet$' 60 || return 1
  "$ax" wait "$pid" '^Use a hardware wallet$' 10 || return 1
  echo "Welcome: Create, Restore and Use a hardware wallet offered"
}
trezor_no_device() {
  local connect='^(Connect|Show first address on Trezor)$'
  "$ax" press "$pid" '^Use a hardware wallet$' 30 || return 1
  "$ax" wait "$pid" '^Connect your Trezor( Model T)?$' 30 || return 1
  "$ax" press "$pid" "$connect" 30 AXButton || return 1
  local msg
  msg=$("$ax" wait "$pid" '^(No Trezor found|Close other wallet apps|The Trezor disconnected|DashPay could not verify)' 90) || return 1
  echo "error shown: $msg"
  "$ax" wait "$pid" "$connect" 30 >/dev/null || { echo "the connect button did not come back"; return 1; }
  [[ -z "$(system_prompts)" ]] || { echo "a system prompt appeared: $(system_prompts)"; return 1; }
  "$ax" press "$pid" '^Back$' 30 AXButton || return 1
  "$ax" wait "$pid" '^Create a new wallet$' 30 || return 1
  echo "no device: \"$msg\"; back to Welcome"
}
create_wallet() {
  "$ax" press "$pid" '^Create a new wallet$' 30 || return 1
  "$ax" wait "$pid" '^Choose a passphrase$' 60 || return 1
  # Mismatched entries are refused first.
  "$ax" set "$pid" secure:0 "$pass" || return 1
  "$ax" set "$pid" secure:1 "${pass}x" || return 1
  "$ax" press "$pid" '^Continue$' 30 AXButton || return 1
  "$ax" wait "$pid" '^The supplied passphrases do not match\.$' 15 || { echo "no mismatch error"; return 1; }
  "$ax" set "$pid" secure:0 "$pass" || return 1
  "$ax" set "$pid" secure:1 "$pass" || return 1
  "$ax" press "$pid" '^Continue$' 30 AXButton || return 1
  "$ax" wait "$pid" '^Your recovery phrase$' 90 >/dev/null || return 1
  sleep 1
  words=(); while IFS= read -r w; do words+=("$w"); done < <("$ax" texts "$pid" '^[a-z]{3,8}$' | LC_ALL=C grep -E '^[a-z]{3,8}$')
  [[ ${#words[@]} -eq 12 ]] || { echo "read ${#words[@]} phrase words, not 12"; return 1; }
  "$ax" press "$pid" '^I have saved my recovery phrase somewhere safe$' 30 >/dev/null || return 1
  "$ax" press "$pid" '^Continue$' 30 AXButton >/dev/null || return 1
  "$ax" wait "$pid" '^Verify your recovery phrase$' 60 >/dev/null || return 1
  sleep 1
  slots=(); while IFS= read -r w; do slots+=("$w"); done < <("$ax" texts "$pid" '^Word [0-9]+$')
  [[ ${#slots[@]} -ge 1 ]] || { echo "no verify slots"; return 1; }
  for s in "${slots[@]}"; do
    i=$(( ${s#Word } - 1 ))
    "$ax" press "$pid" "^${words[$i]}\$" 20 AXButton >/dev/null 2>&1 || { echo "could not choose the word for $s"; return 1; }
    sleep 0.5
  done
  words=()
  "$ax" wait "$pid" '^Your wallet is ready$' 120 || return 1
  echo "mismatch refused; 12-word phrase; ${#slots[@]} words verified; wallet created"
}
open_created() {
  "$ax" press "$pid" '^Open wallet$' 30 || return 1
  "$ax" wait "$pid" '^Receive$' 60 || return 1
  echo "Home of the created wallet"
}
quick_unlock() {
  settings_tab Security || return 1
  "$ax" wait "$pid" '^Quick unlock$' 30 || return 1
  local t
  if t=$("$ax" wait "$pid" '^Not available on this computer\.' 15); then
    echo "Quick unlock: $t"
  else
    echo "no 'not available' text; buttons: $("$ax" buttons "$pid" 'Touch ID|quick unlock' | tr '\n' ';')"
    return 1
  fi
  if "$ax" buttons "$pid" '^(Turn on|Use) Touch ID$' | grep -q .; then echo "a Touch ID button is offered without biometrics"; return 1; fi
  sleep 3
  local p; p=$(system_prompts)
  [[ -z "$p" ]] || { echo "a system prompt appeared: $p"; return 1; }
  echo "Quick unlock shows not available, no Touch ID button, no system prompt"
}
auto_lock() {
  settings_tab Security || return 1
  "$ax" select "$pid" '1 minute|5 minutes|Never|Lock automatically' '^1 minute$' '1' || return 1
  "$ax" press "$pid" '^Home$' 30 >/dev/null || return 1
  echo "idle for up to 100 s"
  "$ax" wait "$pid" '^Unlock wallet$' 100 || { echo "not locked 100 s after choosing 1 minute"; return 1; }
  [[ -z "$(system_prompts)" ]] || { echo "a system prompt appeared at lock: $(system_prompts)"; return 1; }
  "$ax" set "$pid" secure:0 "wrong ${pass}" || return 1
  "$ax" press "$pid" '^Unlock$' 30 AXButton || return 1
  local refused=1
  "$ax" wait "$pid" '^(Wrong passphrase\.|The passphrase entered for the wallet decryption was incorrect\.)' 30 || { echo "no wrong-passphrase error"; refused=0; }
  "$ax" set "$pid" secure:0 "$pass" || return 1
  "$ax" press "$pid" '^Unlock$' 30 AXButton || return 1
  "$ax" wait "$pid" '^Receive$' 60 || return 1
  settings_tab Security >/dev/null && "$ax" select "$pid" '1 minute' '^Never$' 'N' >/dev/null 2>&1 || echo "could not set auto-lock back to Never"
  ((refused)) || { echo "no wrong-passphrase error"; return 1; }
  echo "locked after 1 minute idle; wrong passphrase refused; unlocked"
}
updates() {
  settings_tab About || return 1
  "$ax" wait "$pid" '^Updates$' 30 || return 1
  # Only a release candidate has the checkbox, off in this fresh data folder.
  local r track=off
  if "$ax" wait "$pid" '^Get release candidates$' 5 >/dev/null 2>&1; then
    "$ax" press "$pid" '^Get release candidates$' 30 AXCheckBox || return 1
    track=on
    sleep 2
  fi
  "$ax" press "$pid" '^Check for updates$' 60 AXButton || return 1
  r=$("$ax" wait "$pid" '^(DashPay Desktop is up to date\.|DashPay Desktop .* is available\.|DashPay Desktop could not reach|No update information|This build of DashPay Desktop does not update itself|This build doesn.t update itself|This copy can.t update itself|Couldn.t reach the update server|DashPay Desktop is running from the disk image|The update did not pass)' 120) || return 1
  # DW_QA_NO_FEED=1: there is no stable update to find (ci/github/stable-feed.sh).
  [[ "$r" == "DashPay Desktop is up to date." || "$r" == *"is available."* ]] ||
    [[ "${DW_QA_NO_FEED:-}" == 1 && "$track" == off && "$r" == "No update information"* ]] || { echo "update check result: $r"; return 1; }
  echo "update check with release candidates $track: $r"
}
# Opt-in (DW_QA_UPDATE_INSTALL=1, on an older release): download the update the check found,
# install it and restart into it; the relaunched app must be the newer build.
update_install() {
  local want="${DW_QA_UPDATE_TO:?}"
  "$ax" wait "$pid" "^DashPay Desktop ${want//./\\.} is available\\.\$" 30 || return 1
  # Where the sidebar's update button is: it becomes Restart to update once the update is installed.
  # The runner's screen is narrower than the window: bring its left edge on screen.
  "$ax" move "$pid" 0 30
  sleep 1
  local at; at=$("$ax" frame "$pid" '^Update available$' 2>/dev/null || true)
  echo "sidebar update button at ${at:-?}"
  "$ax" press "$pid" '^Download and install$' 30 AXButton || return 1
  local r
  r=$("$ax" wait "$pid" '^(DashPay Desktop .* is downloaded and ready to install\.|DashPay Desktop .* is installed\.|The update (could not|did not))' 600) || return 1
  echo "after download: $r"
  [[ "$r" == DashPay* ]] || return 1
  shot update-downloaded >/dev/null
  local old=$pid
  if ! "$ax" press "$pid" '^(Install and restart|Restart now|Restart to update)$' 30 AXButton; then
    echo "the app's accessibility tree after the install (this tool trusted: $("$ax" trusted 2>&1)):"
    "$ax" probe "$pid"
    [[ -n "$at" ]] || return 1
    # The sidebar button opens the Updates card; its Restart now button restarts. Found by OCR.
    echo "clicking Restart to update at $at"
    "$ax" click $at || return 1
    sleep 2
    local screen="$out/update-restart-screen.png" xy
    screencapture -x "$screen"
    xy=$("$ax" ocr "$screen" '^Restart now$') || return 1
    echo "clicking Restart now at $xy"
    "$ax" click $xy || return 1
    sleep 1
    "$ax" click $xy >/dev/null
  fi
  for _ in $(seq 60); do kill -0 "$old" 2>/dev/null || break; sleep 1; done
  kill -0 "$old" 2>/dev/null && { echo "the app did not close to install"; return 1; }
  local new=""
  for _ in $(seq 120); do new=$(pgrep -n -f "^$exe" || true); [[ -n "$new" ]] && break; sleep 1; done
  [[ -n "$new" ]] || { echo "the app did not open again within 120 s"; return 1; }
  pid=$new
  echo "relaunched as pid $pid: $(ps -o args= -p "$pid" | cut -c1-200)"
  grep -a -q -F "$want" "$exe" || { echo "the installed binary does not carry $want"; return 1; }
  codesign --verify --deep --strict "$app" 2>&1 || return 1
  spctl --assess --type execute -vv "$app" 2>&1 | head -n 3
  for _ in $(seq 120); do [[ -n "$("$bin/window-id" "$pid" 2>/dev/null)" ]] && break; sleep 1; done
  [[ -n "$("$bin/window-id" "$pid" 2>/dev/null)" ]] || { echo "the relaunched app shows no window"; return 1; }
  sleep 10
  local seen
  if seen=$("$ax" wait "$pid" '^(Unlock wallet|Receive|Welcome to DashPay Desktop|DashPay Desktop is an early release)$' 60 2>&1); then
    echo "relaunched app shows: $seen"
  else
    echo "no accessibility read of the relaunched app (this tool trusted: $("$ax" trusted 2>&1)): $seen"
    "$ax" probe "$pid"
  fi
  echo "updated in place to $want and relaunched with a window"
}
restore_wallet() {
  # After an update relaunch the app starts locked.
  if "$ax" wait "$pid" '^Unlock wallet$' 3 >/dev/null 2>&1; then
    "$ax" set "$pid" secure:0 "$pass" || return 1
    "$ax" press "$pid" '^Unlock$' 30 AXButton || return 1
    "$ax" wait "$pid" '^Receive$' 60 >/dev/null || return 1
  fi
  home || true
  settings_tab Wallets || return 1
  "$ax" press "$pid" '^Add wallet' 30 || return 1
  "$ax" press "$pid" '^Restore from recovery phrase$' 30 || return 1
  if "$ax" wait "$pid" '^Unlock wallet$' 5 >/dev/null 2>&1; then
    "$ax" set "$pid" secure:0 "$pass" || return 1
    "$ax" press "$pid" '^Unlock$' 30 AXButton || return 1
  fi
  "$ax" wait "$pid" '^Restore a wallet$' 60 || return 1
  "$ax" set "$pid" textarea:0 "$phrase" >/dev/null || return 1
  "$ax" press "$pid" '^Advanced options(:| \(|$)' 60 || return 1
  "$ax" press "$pid" '^A block height$' 30 || return 1
  "$ax" set "$pid" 'field:Block height' "$height" || return 1
  "$ax" press "$pid" '^Restore wallet$' 30 AXButton || return 1
  "$ax" wait "$pid" '^Your wallet is ready$' 180 || return 1
  "$ax" press "$pid" '^Open wallet$' 30 || return 1
  "$ax" wait "$pid" '^Receive$' 60 || return 1
  echo "restored from height $height"
}
synced_balance() {
  echo "waiting up to ${sync_s}s for Up to date and a balance"
  local t0=$SECONDS
  "$ax" wait "$pid" '^(Up to date|Synced)$' "$sync_s" || { echo "not up to date after ${sync_s}s"; return 1; }
  local b
  b=$("$ax" wait "$pid" '^(0[.,]0*[1-9]|[1-9])[0-9]*([.,][0-9]+)? t?DASH' 300) || { echo "up to date but no non-zero balance shown"; return 1; }
  echo "up to date after $((SECONDS - t0)) s; balance $b"
}
# Receive's testnet address, on stdout.
shown_address() {
  "$ax" press "$pid" '^Receive$' 30 >/dev/null || return 1
  local a=""
  for _ in $(seq 90); do
    a=$("$ax" texts "$pid" '^y[1-9A-HJ-NP-Za-km-z]{33}$' | head -n 1)
    [[ -n "$a" ]] || a=$("$ax" wait "$pid" '^QR code of y[1-9A-HJ-NP-Za-km-z]{33}$' 1 2>/dev/null) && a=${a#QR code of }
    [[ -n "$a" ]] && break
    sleep 1
  done
  [[ -n "$a" ]] || { echo "no testnet address shown" >&2; return 1; }
  echo "$a"
}
receive() {
  local a; a=$(shown_address) || return 1
  echo "$a" >"$out/.receive-address"
  "$ax" wait "$pid" "^QR code of " 30 >/dev/null || { echo "address $a but no QR code"; return 1; }
  echo "testnet address $a with its QR code"
}
send() {
  local to; to=$(cat "$out/.receive-address")
  "$ax" press "$pid" '^Send$' 30 || return 1
  "$ax" press "$pid" '^Send to an address' 10 >/dev/null 2>&1 || true
  "$ax" set "$pid" 'field:Dash address|^Send to' "$to" || return 1
  "$ax" set "$pid" 'field:^Amount' 0.01 || return 1
  # Send pays from Shielded first where there is some (#3120); this step tests the Dash wallet's payment.
  "$ax" press "$pid" '^Dash wallet' 20 AXRadioButton || { echo "no Dash wallet to choose under From"; return 1; }
  # Shielded's confirmation has the same title, so the choice is read back first: a radio button's value is 1 when chosen.
  "$ax" chosen "$pid" '^Dash wallet' 20 || { echo "the Dash wallet isn't the balance chosen under From; nothing sent"; return 1; }
  "$ax" press "$pid" '^Review$' 120 AXButton || { echo "Review never enabled"; return 1; }
  "$ax" wait "$pid" '^Confirm payment$' 60 || return 1
  local begin; begin=$(date +%s)
  "$ax" press "$pid" '^Send$' 60 AXButton@last || return 1
  if "$ax" wait "$pid" '^Enter your passphrase to send this payment\.$' 5 >/dev/null 2>&1; then
    "$ax" set "$pid" secure:0 "$pass" || return 1
    "$ax" press "$pid" '^Send$' 30 AXButton@last || return 1
  fi
  local r
  r=$("$ax" wait "$pid" '^(Payment sent|Payment not sent|Payment status unknown)$' 180) || return 1
  [[ "$r" == "Payment sent"* ]] || { echo "result: $r"; return 1; }
  echo "$begin" >"$out/.sent-at"
  "$ax" press "$pid" '^Done$' 30 AXButton@last >/dev/null || return 1
  "$ax" gone "$pid" '^Payment sent$' 30 >/dev/null || return 1
  echo "0.01 tDASH sent to own address $to: Payment sent"
}
# As a user who leaves From alone: Send picks Shielded, which moves to the Dash wallet and pays from there.
send_shielded() {
  local to from r held; to=$(cat "$out/.receive-address")
  home || return 1
  "$ax" press "$pid" '^Send$' 30 || return 1
  "$ax" press "$pid" '^Send to an address' 10 >/dev/null 2>&1 || true
  "$ax" set "$pid" 'field:Dash address|^Send to' "$to" || return 1
  "$ax" set "$pid" 'field:^Amount' 0.001 || return 1
  # What Shielded holds, read off its choice under From: "0.19 of 0.49 tDASH" while a part of it waits, or "0.49 tDASH".
  # It grows while Shielded is still read, so too little is said only after a while.
  local enough=0
  for _ in $(seq 60); do
    held=$("$ax" texts "$pid" '.' | awk 'last == "Shielded balance" && /^[0-9.]+ .*tDASH$/ { print; exit } { last = $0 }')
    if [[ -n "$held" ]] && awk -v h="${held%% *}" 'BEGIN { exit !(h >= 0.005) }'; then enough=1; break; fi
    alive || return 1
    sleep 5
  done
  ((enough)) || { echo "too little Shielded balance in the test wallet after 5 minutes: ${held:-none shown}; nothing sent"; return 1; }
  "$ax" press "$pid" '^Review$' 120 AXButton || { echo "Review never enabled"; return 1; }
  "$ax" wait "$pid" '^Confirm payment$' 60 || return 1
  # The text after "From" in the confirmation, not the one on the page under it.
  from=$("$ax" texts "$pid" '.' | awk '$0 == "Confirm payment" { seen = 1; label = 0; got = ""; next } !seen || got != "" { next } $0 == "From" { label = 1; next } label { got = $0 } END { print got }')
  [[ "$from" == "Shielded balance" ]] || { echo "the confirmation says From '$from', not Shielded balance, which holds $held; nothing sent"; return 1; }
  # Send, the passphrase if asked, and the result: whichever shows, for 15 minutes. A payment refused before it starts leaves the
  # confirmation there, its Send button ready again (until the payment starts, the button is off).
  local t0=$SECONDS all window asked=0 send_asked=0 back=0 sends
  sends=$("$ax" buttons "$pid" '^Send$' | wc -l)
  "$ax" press "$pid" '^Send$' 60 AXButton@last || return 1
  while :; do
    sleep 2
    all=$("$ax" texts "$pid" '.')
    if grep -qxF 'Payment sent' <<<"$all"; then break; fi
    # The payment's window alone, from its title on.
    window=$(awk '/^(Confirm payment|Sending payment|Payment (pending|not sent|status unknown))$/ { seen = 1; got = "" } seen { got = got $0 "\n" } END { printf "%s", got }' <<<"$all")
    r=$(tr '\n' ' ' <<<"$window" | tail -c 500)
    # The sentence comes after its reason: "The network rejected the transaction. The payment was not sent."
    if grep -qE '^(Payment not sent|Payment status unknown|.* The payment was not sent\.)$' <<<"$window"; then echo "result: $r"; return 1; fi
    if grep -qxF 'Enter your passphrase to authorize this payment.' <<<"$all"; then
      back=0
      if ((!asked)); then
        asked=1
        "$ax" set "$pid" secure:0 "$pass" || return 1
        "$ax" press "$pid" '^Authorize$' 30 AXButton || return 1
      fi
    elif ((!send_asked)) && grep -qxF 'Enter your passphrase to send this payment.' <<<"$window"; then
      # Shielded can refuse to pay the address directly, for example with too many notes; this is the window it then pays through.
      back=0
      send_asked=1
      "$ax" set "$pid" secure:0 "$pass" || return 1
      "$ax" press "$pid" '^Send$' 30 AXButton@last || return 1
    elif grep -qxF 'Confirm payment' <<<"$all" && (($("$ax" buttons "$pid" '^Send$' enabled | wc -l) >= sends)); then
      back=$((back + 1))
    else
      back=0
    fi
    ((back < 5)) || { echo "refused; the app shows: $r"; return 1; }
    alive || return 1
    ((SECONDS - t0 < 900)) || { echo "no result after 900 s; the app shows: $r"; return 1; }
  done
  "$ax" press "$pid" '^Done$' 30 AXButton@last >/dev/null || return 1
  "$ax" gone "$pid" '^Payment sent$' 30 >/dev/null || return 1
  echo "0.001 tDASH from Shielded balance to own address $to: Payment sent after $((SECONDS - t0)) s; Shielded held $held"
}
activity() {
  local begin now today t at day wanted row=""
  read -r begin <"$out/.sent-at" || { echo "no time kept of this run's payment"; return 1; }
  "$ax" press "$pid" '^Activity$' 30 || return 1
  # The test wallet has payments to itself of other runs, so the newest one must be from the day and the minutes since this
  # run sent its own. Runs take turns. The row says when the wallet saw the payment, or its block's time if that is earlier.
  for _ in $(seq 30); do
    now=$(date +%s); today=$(date -r "$now" +%F); wanted=""
    for ((t = begin - 60; t < now + 60; t += 60)); do
      at=$((t < now ? t : now)); day=Yesterday
      [[ $(date -r "$at" +%F) != "$today" ]] || day=Today
      wanted+="|$day: Sent to yourself $(LC_ALL=C date -r "$at" '+%l:%M.%p' | tr -d ' ')"
    done
    # A row says the time alone; its day is the heading above it.
    "$ax" dump "$pid" "$out/.activity" >/dev/null
    row=$(awk '/ AXHeading .* \| 3$/ { day = $0; sub(/^ *AXHeading /, "", day); sub(/ \| 3$/, "", day) }
      / AXButton Sent to yourself / { sub(/^ *AXButton /, ""); print day ": " $0; exit }' "$out/.activity")
    rm -f "$out/.activity"
    if grep -qE "^(${wanted#|})" <<<"$row"; then
      echo "Activity lists this run's payment: $row"
      return 0
    fi
    sleep 2
  done
  "$ax" buttons "$pid" 'tDASH' | head -n 6
  echo "this run's payment isn't in Activity after 60 s; the newest one to itself: ${row:-none}; looked for ${wanted#|}"
  return 1
}
shielded_receive() {
  "$ax" press "$pid" '^Receive$' 30 || return 1
  "$ax" press "$pid" '^Shielded$' 30 || return 1
  local r
  r=$("$ax" wait "$pid" '^(Your Shielded address|This version of DashPay Desktop doesn.t show a Shielded address|Shielded addresses aren.t available)' 90) || return 1
  echo "Receive ▸ Shielded: $r"
}
shield() {
  home || return 1
  "$ax" press "$pid" '^Transfer$' 30 || return 1
  "$ax" wait "$pid" '^Transfer$' 30 >/dev/null || return 1
  if ! "$ax" wait "$pid" '^To:? Shielded' 3 >/dev/null 2>&1; then
    "$ax" press "$pid" '^To(:| )' 30 || return 1
    "$ax" press "$pid" '^Shielded' 30 || return 1
  fi
  local off
  if off=$("$ax" wait "$pid" '^(This version of DashPay Desktop doesn.t move funds into Shielded|Moving into Shielded isn.t available)' 5 2>/dev/null); then
    echo "shielding is off in this build: $off"; return 0
  fi
  "$ax" set "$pid" 'field:^Amount' 0.01 || return 1
  "$ax" press "$pid" '^Continue$' 180 AXButton@last || { echo "Continue never enabled"; return 1; }
  "$ax" press "$pid" '^(Confirm|Shield$)' 120 AXButton@last || return 1
  if "$ax" wait "$pid" '^Passphrase$' 5 >/dev/null 2>&1; then
    "$ax" set "$pid" secure:0 "$pass" || return 1
    "$ax" press "$pid" '^Authorize$' 30 AXButton || return 1
  fi
  local r
  r=$("$ax" wait "$pid" '(was added to Shielded|Added to Shielded|^Your Shielded balance on Home updates after sync|^Not added yet|failed|could not|couldn.t)' 900) || return 1
  echo "shield 0.01: $r"
  local ok='was added to Shielded|Added to Shielded|updates after sync'
  [[ "$r" =~ $ok ]] || return 1
  "$ax" texts "$pid" 'was added to Shielded'
  "$ax" press "$pid" '^Done$' 30 AXButton@last >/dev/null || return 1
  echo "shield 0.01: $r"
}
# Home after the shield: the balance rows and any unfinished transfer, over 3 minutes.
after_shield() {
  home || return 1
  local i unfinished='(not applied yet|^Couldn.t add .* to (Shielded|Platform)|^Can.t confirm .* reached (Shielded|Platform)|to (Shielded|Platform) is taking longer than usual)'
  for i in 1 2 3 4 5 6; do
    sleep 30
    echo "--- after $((i * 30)) s"
    "$ax" texts "$pid" '(tDASH|Unfinished|not applied|not finished|pending|locked to add|Shielded|Core|Syncing|Up to date)' | head -n 20
    "$ax" buttons "$pid" '(tDASH|Finish)' | head -n 5
    "$ax" texts "$pid" "$unfinished" | grep -q . || break
  done
  shot after-shield-home >/dev/null
  if "$ax" texts "$pid" "$unfinished" | grep -q .; then echo "still unfinished after $((i * 30)) s: $("$ax" texts "$pid" "$unfinished" | head -n 1)"; return 1; fi
  echo "no unfinished transfer after $((i * 30)) s"
}

# Settings ▸ About: the Version row names the tag's version followed by its commit (the bare Engine version never matches).
about() {
  settings_tab About || return 1
  local want="${TAG:-}"
  want=${want#v}
  [[ -n "$want" ]] || want=$(defaults read "$app/Contents/Info.plist" CFBundleShortVersionString)
  local v
  v=$("$ax" show "$pid" "^v?${want//./\\.}( \\(| \\u00B7 |\\+)[0-9a-f]{7,}" 30) || {
    echo "no version line reading $want; texts: $("$ax" texts "$pid" '^v?[0-9]+\.[0-9]+\.[0-9]+' | head -n 5 | tr '\n' ';')"
    return 1
  }
  local commit; commit=$(grep -o -E '[0-9a-f]{7,40}' <<<"$v" | head -n 1)
  if [[ -n "$commit" && -n "${EXPECTED_SHA:-}" && "$EXPECTED_SHA" != "$commit"* ]]; then
    echo "About names commit $commit, not ${EXPECTED_SHA:0:9}"; return 1
  fi
  "$ax" wait "$pid" '^Version$' 10 >/dev/null || return 1
  echo "Settings ▸ About: Version $v"
}
# Tools ▸ Information from the menu bar: a candidate shows the pre-release warning; a final release
# does not. The banner shows only the most severe warning, so a more severe one is waited out.
information() {
  "$ax" menu "$pid" '^Tools$' '^Information$' || "$ax" key "$pid" 34 cmd+shift || return 1
  "$ax" wait "$pid" '^Client version$' 60 >/dev/null || return 1
  local warn='^This is a pre-release test build - use at your own risk - do not use for mining or merchant applications$' w
  local other='^(The wallet was not shut down cleanly|Sync has not made progress|Check your computer.s date|Dash Platform data cannot be verified)'
  if w=$("$ax" texts "$pid" "$other" | head -n 1) && [[ -n "$w" ]]; then echo "a more severe warning shows first: $w"; fi
  if [[ "${TAG:-}" == *-* ]]; then
    w=$("$ax" show "$pid" "$warn" 120) || {
      echo "no pre-release warning after 120 s; banner: $("$ax" texts "$pid" "$other" | tr '\n' ';')"
      return 1
    }
    echo "Tools ▸ Information warns: $w"
  else
    "$ax" gone "$pid" "$other" 120 >/dev/null || { echo "a more severe warning still shows after 120 s"; return 1; }
    sleep 3
    "$ax" gone "$pid" "$warn" 1 >/dev/null || { echo "a final release shows the pre-release warning"; return 1; }
    echo "Tools ▸ Information: no pre-release warning on a final release"
  fi
}
# Send's recipient row ▸ Image opens the QR image chooser (#2107): cancel it, then open a QR code of
# this wallet's address, which fills the recipient. No crash report of the app may appear meanwhile.
image_panel_up() {
  "$ax" wait "$pid" '^Open QR Code Image$' 20 || "$ax" role "$pid" AXSheet 10
}
image_panel_gone() {
  "$ax" role "$pid" AXSheet 30 gone >/dev/null && "$ax" gone "$pid" '^Open QR Code Image$' 30
}
# Closes a chooser a failed step left open, so the steps after it see the app.
dismiss_image_panel() {
  local i
  for i in 1 2; do
    "$ax" role "$pid" AXSheet 1 gone >/dev/null 2>&1 && return 0
    "$ax" key "$pid" 53 - hid >/dev/null
    sleep 1
  done
  "$ax" press "$pid" '^Cancel$' 3 AXButton@last >/dev/null 2>&1
  "$ax" role "$pid" AXSheet 10 gone >/dev/null 2>&1 || echo "the chooser is still open"
}
send_image() {
  local r=0
  send_image_flow || r=$?
  rm -f "$HOME/Documents/dw-qa-address.png"
  ((r == 0)) || dismiss_image_panel
  return $r
}
send_image_flow() {
  local to; to=$(shown_address) || return 1
  # In Documents, where the chooser opens.
  local png="$HOME/Documents/dw-qa-address.png"
  mkdir -p "$(dirname "$png")"
  "$ax" qr "$to" "$png" || return 1
  "$ax" press "$pid" '^Send$' 30 >/dev/null || return 1
  "$ax" press "$pid" '^Send to an address' 10 >/dev/null 2>&1 || true
  "$ax" value "$pid" 'Dash address|^Send to' >/dev/null || "$ax" wait "$pid" '^Send to$' 30 >/dev/null || return 1
  "$ax" press "$pid" '^Image$' 30 AXButton || return 1
  image_panel_up || { echo "no file chooser after Image"; "$ax" probe "$pid"; return 1; }
  shot send-image-panel screen
  "$ax" press "$pid" '^Cancel$' 30 AXButton@last || return 1
  image_panel_gone || return 1
  sleep 3
  alive || return 1
  "$ax" wait "$pid" '^Image$' 10 >/dev/null || { echo "Send is not shown after Cancel"; return 1; }
  echo "cancelled; app alive, Send shown"
  "$ax" press "$pid" '^Image$' 30 AXButton || return 1
  image_panel_up || return 1
  # Go to the file as a person types it (the chooser is hosted by the system, so the keys go through
  # it): Cmd+Shift+G, its path, Return. Else select its row in the chooser. Then Open.
  "$ax" key "$pid" 5 cmd+shift hid || return 1
  sleep 2
  "$ax" key "$pid" 0 cmd hid >/dev/null
  "$ax" type "$pid" "$png" hid || return 1
  sleep 1
  "$ax" key "$pid" 36 - hid || return 1
  sleep 2
  if "$ax" role "$pid" AXSheet 3 >/dev/null 2>&1; then
    shot send-image-chosen screen
    "$ax" press "$pid" '^Open$' 5 AXButton@last 2>/dev/null || {
      echo "Open not enabled after Go to Folder; selecting the file's row"
      "$ax" pick "$pid" '^dw-qa-address(\.png)?$' 20 || return 1
      shot send-image-row screen
      "$ax" press "$pid" '^Open$' 20 AXButton@last || return 1
    }
  fi
  image_panel_gone || return 1
  local held=""
  for _ in $(seq 30); do
    held=$("$ax" value "$pid" 'Dash address|^Send to' 2>/dev/null || true)
    [[ "$held" == "$to" ]] && break
    sleep 1
  done
  [[ "$held" == "$to" ]] || { echo "the recipient holds \"$held\", not $to"; return 1; }
  sleep 3
  alive || return 1
  crash_reports >"$out/.crashes-after"
  echo "crash reports of the app before the step: $(tr '\n' ' ' <"$out/.crashes-before")"
  echo "crash reports of the app now: $(tr '\n' ' ' <"$out/.crashes-after")"
  local new; new=$(comm -13 "$out/.crashes-before" "$out/.crashes-after")
  [[ -z "$new" ]] || { echo "new crash report: $new"; return 1; }
  echo "Image: chooser cancelled, then a QR image filled the recipient with $to; app alive; no crash report"
}

step first-launch "" first_launch || { kill "$pid" 2>/dev/null; exit 1; }
step welcome first-launch welcome
step trezor-no-device welcome trezor_no_device
step create-wallet welcome create_wallet
step created-home create-wallet open_created
step about created-home about
step information created-home information
step send-image created-home send_image
step quick-unlock created-home quick_unlock
step auto-lock created-home auto_lock
step updates created-home updates
[[ "${DW_QA_UPDATE_INSTALL:-}" == 1 ]] && step update-install updates update_install
step restore-wallet created-home restore_wallet
step synced-balance restore-wallet synced_balance
step receive restore-wallet receive
step send synced-balance,receive send
step activity send activity
step shielded-receive restore-wallet shielded_receive
step shield synced-balance shield
step after-shield shield after_shield
# Send picks Shielded by itself from 1.0.3-rc.2 on (#3120). Intel Macs run the same page and engine, only slower.
if [[ $(uname -m) == arm64 && ! "${TAG:-}" =~ ^v1\.0\.([0-2](-rc\..*)?|3-rc\.1)$ ]]; then
  step send-shielded synced-balance,receive send_shielded
fi
step still-running first-launch alive

kill "$pid" 2>/dev/null || true
sleep 2
{
  echo "| step | result | s | detail | screenshot |"
  echo "|---|---|---|---|---|"
  awk -F'\t' '{gsub(/\|/,"/",$4); print "| "$1" | "$2" | "$3" | "$4" | "$5" |"}' "$out/steps.tsv"
} >"$out/summary.md"
cat "$out/summary.md"
! grep -q $'\tFAIL\t' "$out/steps.tsv"
