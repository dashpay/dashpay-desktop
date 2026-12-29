#!/usr/bin/env bash
# Checks the Android shell's resume watchdog (MainActivity.watchResume) on a running emulator or
# device with a debuggable build of the app open and unlocked (DevTools needs a debuggable app):
#
#   scripts/android-resume-check.sh [serial]
#
# 1. A healthy resume: the app goes to the background and comes back; the watchdog stays silent.
# 2. A dead renderer: the page's main thread is held for 6 s across the resume; the watchdog must
#    log "resume: web view silent" within a few seconds, and the page answers again afterwards.
# Needs adb and Node 22+ (its built-in WebSocket).
set -euo pipefail

serial=${1:-${ANDROID_SERIAL:-emulator-5580}}
adb=(adb -s "$serial")
pkg=org.dash.wallet.mobile
port=${DW_DEVTOOLS_PORT:-9339}

pid=$("${adb[@]}" shell pidof "$pkg") || { echo "FAIL: $pkg is not running" >&2; exit 1; }
"${adb[@]}" forward "tcp:$port" "localabstract:webview_devtools_remote_$pid" >/dev/null
ws=$(curl -s "localhost:$port/json" | grep -o 'ws://[^"]*' | head -1)
[ -n "$ws" ] || { echo "FAIL: no DevTools page (is the build debuggable?)" >&2; exit 1; }

# Runs EXPRESSION in the page and prints its value (or TIMEOUT).
evaluate() {
  node -e '
    const [ws, expression] = process.argv.slice(1);
    const sock = new WebSocket(ws);
    sock.onopen = () => sock.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression, returnByValue: true } }));
    sock.onmessage = (m) => { const r = JSON.parse(m.data); if (r.id === 1) { console.log(JSON.stringify(r.result?.result?.value ?? null)); process.exit(0); } };
    setTimeout(() => { console.log("TIMEOUT"); process.exit(0); }, 10000);
  ' "$ws" "$1"
}

watchdog_lines() { "${adb[@]}" logcat -d -s dw-shell:W | grep -c "resume: web view silent" || true; }

resume() {
  "${adb[@]}" shell am start -n "$pkg/.MainActivity" >/dev/null 2>&1
}

fail=0

"${adb[@]}" logcat -c
"${adb[@]}" shell input keyevent KEYCODE_HOME
sleep 3
resume
sleep 4
healthy=$(watchdog_lines)
if [ "$healthy" = 0 ]; then echo "ok: healthy resume, watchdog silent"; else echo "FAIL: healthy resume logged $healthy watchdog line(s)"; fail=1; fi

"${adb[@]}" logcat -c
"${adb[@]}" shell input keyevent KEYCODE_HOME
sleep 3
evaluate 'setTimeout(() => { const t = Date.now(); while (Date.now() - t < 6000) {} }, 300); "armed"' >/dev/null &
sleep 0.5
resume
sleep 9
dead=$(watchdog_lines)
if [ "$dead" -ge 1 ]; then echo "ok: held renderer, watchdog logged"; else echo "FAIL: held renderer, watchdog silent"; fail=1; fi
answer=$(evaluate '"back"')
if [ "$answer" = '"back"' ]; then echo "ok: page answers after the hold"; else echo "FAIL: page silent after the hold ($answer)"; fail=1; fi

"${adb[@]}" forward --remove "tcp:$port" >/dev/null 2>&1 || true
exit $fail
