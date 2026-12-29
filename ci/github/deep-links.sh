#!/usr/bin/env bash
# Deep links through the OS (U-01): the packaged app registers dash:, pay:, dashwallet: and
# dashpay: and dash-key: (tauri.conf.json plugins.deep-link.desktop.schemes, written by the
# bundler into the .desktop file, Info.plist or the NSIS installer's registry keys), and a link the OS opens
# reaches the running app and is routed.
#
#   ci/github/deep-links.sh linux|macos|windows <app bundle or binary>
#
#   linux    the .deb: extracted, its .desktop file checked and registered in a private
#            XDG_DATA_HOME/XDG_CONFIG_HOME, links opened with xdg-open. Run it under
#            `dbus-run-session -- xvfb-run -a` (the single-instance plugin's D-Bus name).
#   macos    the .app: copied to ~/Applications, registered with LaunchServices, links opened
#            with `open` (the app gets them as `RunEvent::Opened`).
#   windows  the NSIS installer: installed silently per user (HKCU\Software\Classes), links
#            opened with `cmd /c start` (a second launch that forwards them).
#
# The app must be built with the `selftest` feature (`--selftest-link-trace`). It is launched
# once with a link argument on regtest; the script waits for each step in the link trace:
# `received <source> <scheme>` from the shell and `routed <route>` from the renderer
# (dw-app shell/links.rs, apps/desktop/src/app/shellBridge.ts). The data root is the platform
# default, as for a link the OS opens: the opened launch has no `--datadir`, and only a launch
# on the same data root hands its link over (U-01 D2).
#
# CI only on macOS and Windows: there it replaces ~/Applications/DashPay Desktop.app or installs into
# %LOCALAPPDATA%, claims the schemes for the user and uses the default data root. Set
# DW_LINKS_LOCAL=1 to run it anyway. The Linux leg keeps everything under its work directory.
set -euo pipefail

os=${1:?usage: $0 linux|macos|windows <bundle>}
bundle=${2:?usage: $0 linux|macos|windows <bundle>}
if [[ "$os" != linux && -z "${CI:-}" && -z "${DW_LINKS_LOCAL:-}" ]]; then
  echo "deep-links: $os changes the user's apps and URL handlers; CI only (DW_LINKS_LOCAL=1 to override)" >&2
  exit 2
fi
work=${DW_LINKS_WORK:-$(mktemp -d)}
out=${DW_LINKS_OUT:-$work/out}
mkdir -p "$out"
# In the uploaded directory from the start, so a run cut short still leaves its trace.
trace="$out/links.trace"
: > "$trace"

# A timestamped line before each hand-off to the OS, so a hang shows where it stopped.
step() { echo "deep-links: $(date -u +%H:%M:%SZ) $*"; }

# A Base58Check regtest address (version 140, hash160 of twenty 0x11 bytes) and a Base58
# identity id (32 bytes of 7).
ADDRESS=yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV
IDENTITY=US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx
CHAIN=(--network regtest --no-platform --dapi https://127.0.0.1:1)
TIMEOUT=${DW_LINKS_TIMEOUT:-240}

fail() {
  echo "deep-links: FAIL: $*" >&2
  echo "--- trace" >&2
  cat "$trace" >&2 || true
  echo "--- app logs (tail)" >&2
  tail -n 80 "$out"/app*.log >&2 || true
  if [[ "$os" == windows ]]; then
    tasklist > "$out/tasks-at-fail.txt" 2>&1 || true
    powershell -NoProfile -Command "Get-WinEvent -FilterHashtable @{LogName='Application'; StartTime=(Get-Date).AddMinutes(-30)} -ErrorAction SilentlyContinue | Where-Object { \$_.ProviderName -in 'Application Error','Windows Error Reporting','.NET Runtime' } | Format-List TimeCreated,ProviderName,Id,Message" > "$out/app-events.txt" 2>&1 || true
    # The OS-started launch has no console; the same launch run here shows what it printed.
    if [[ -n "${cold_link:-}" ]]; then
      RUST_BACKTRACE=1 DW_LOG=info timeout 90 "$exe" "$cold_link" > "$out/app-cold-direct.log" 2>&1 || echo "exit $?" >> "$out/app-cold-direct.log"
      taskkill //IM dashpay-desktop.exe //F >/dev/null 2>&1 || true
    fi
    powershell -NoProfile -Command "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \$i=New-Object System.Drawing.Bitmap \$b.Width,\$b.Height; [System.Drawing.Graphics]::FromImage(\$i).CopyFromScreen(\$b.Location,[System.Drawing.Point]::Empty,\$b.Size); \$i.Save('$(cygpath -w "$out/screen-at-fail.png")')" || true
  fi
  exit 1
}

# Waits until the trace holds `line` at least `count` times.
expect() {
  local line=$1 count=${2:-1} waited=0
  until [[ $(grep -cxF -- "$line" "$trace" || true) -ge $count ]]; do
    ((waited++ < TIMEOUT)) || fail "no \"$line\" (×$count) in the trace after ${TIMEOUT}s"
    sleep 1
  done
  echo "deep-links: ok: $line (×$count)"
}

app_pid=
stop_app() {
  [[ -n "$app_pid" ]] || return 0
  step "stopping the app"
  case "$os" in
    windows) kill "$app_pid" 2>/dev/null || taskkill //IM dashpay-desktop.exe //F >/dev/null 2>&1 || true ;;
    *) kill "$app_pid" 2>/dev/null || true ;;
  esac
  wait "$app_pid" 2>/dev/null || true
  # Git Bash's wait can return while dashpay-desktop.exe is still exiting; a launch then would hand
  # its link to the dying instance's single-instance window and exit (proof run 46164331281).
  if [[ "$os" == windows ]]; then
    local waited=0
    while tasklist //FI "IMAGENAME eq dashpay-desktop.exe" //NH | grep -qi dashpay-desktop.exe; do
      ((waited++ < 30)) || { taskkill //IM dashpay-desktop.exe //F >/dev/null 2>&1 || true; break; }
      sleep 1
    done
    # A hard-stopped host leaves its WebView2 processes holding the profile for a while; a
    # quit would have closed them. Logged first, so the run shows whether any were left.
    tasklist //FI "IMAGENAME eq msedgewebview2.exe" > "$out/webview2-after-stop.txt" 2>&1 || true
    waited=0
    while tasklist //FI "IMAGENAME eq msedgewebview2.exe" //NH | grep -qi msedgewebview2.exe; do
      ((waited++ < 15)) || { taskkill //IM msedgewebview2.exe //F >/dev/null 2>&1 || true; break; }
      sleep 1
    done
    # How long the profile stays locked after that (#1314), recorded in the background: the cold
    # start goes ahead at once, so the app's own wait for the profile is what gets tested. Chromium
    # deletes the lock file on close; checking that it exists opens no handle that could clash.
    local profile_lock
    profile_lock="$(cygpath -u "$LOCALAPPDATA")/org.dash.wallet.desktop/EBWebView/lockfile"
    (
      for i in $(seq 0 180); do
        [[ -e "$profile_lock" ]] || { echo "WebView2 profile lock gone ${i} s after the stop"; exit 0; }
        sleep 1
      done
      echo "WebView2 profile lock still there 180 s after the stop"
    ) > "$out/webview2-lock.txt" 2>&1 &
  fi
}
# The app the OS started (U-01 D25), by its executable's path: ours, never a wallet the user runs.
# With `quiet` (the EXIT trap) it neither fails nor waits.
stop_os_started() {
  case "$os" in
    windows) taskkill //IM dashpay-desktop.exe //F >/dev/null 2>&1 || true ;;
    *)
      local pids waited=0
      pids=$(pgrep -f -- "$1" || true)
      if [[ -n "${2:-}" ]]; then
        # shellcheck disable=SC2086
        [[ -z "$pids" ]] || kill $pids 2>/dev/null || true
        return 0
      fi
      [[ -n "$pids" ]] || fail "no running $1"
      # shellcheck disable=SC2086
      kill $pids
      while pgrep -f -- "$1" >/dev/null; do
        ((waited++ < 30)) || fail "$1 did not exit"
        sleep 1
      done
      ;;
  esac
}
cleanup() {
  stop_app
  [[ -z "${exe:-}" ]] || stop_os_started "$exe" quiet
  [[ "$os" != macos ]] || launchctl unsetenv DW_SELFTEST_LINK_TRACE
}
trap cleanup EXIT

case "$os" in
  linux)
    root="$work/root"
    step "extracting $bundle"
    dpkg-deb -x "$bundle" "$root"
    desktop=$(find "$root/usr/share/applications" -name '*.desktop' | head -n 1)
    [[ -n "$desktop" ]] || fail "no .desktop file in $bundle"
    cp "$desktop" "$out/"
    for scheme in dash pay dashwallet dashpay dash-key; do
      grep -qE "^MimeType=(.*;)?x-scheme-handler/$scheme(;|$)" "$desktop" || fail "$desktop does not claim x-scheme-handler/$scheme"
    done
    grep -q '^Exec=.* -- %u$' "$desktop" || fail "$desktop does not end options before the link (%u): $(grep '^Exec=' "$desktop")"
    # Software centres show the AppStream metainfo's name, developer, license and icon (launchable).
    metainfo="$root/usr/share/metainfo/org.dash.wallet.desktop.metainfo.xml"
    [[ -f $metainfo ]] || fail "no AppStream metainfo in $bundle"
    grep -qF "<launchable type=\"desktop-id\">$(basename "$desktop")</launchable>" "$metainfo" || fail "the metainfo launches $(grep '<launchable' "$metainfo")"
    if command -v appstreamcli > /dev/null; then
      appstreamcli validate-tree --no-net "$root" || fail "appstreamcli rejects the .deb's metainfo"
    else
      echo "::warning::deep-links: appstreamcli is not installed; the .deb's metainfo was not validated"
    fi
    export XDG_DATA_HOME="$work/share" XDG_CONFIG_HOME="$work/config" HOME="$work/home"
    mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME" "$HOME"
    # Register the extracted desktop entry in the isolated XDG profile.
    name=dashpay-desktop.desktop
    [[ $(basename "$desktop") == "$name" ]] || fail "wrong desktop entry: $desktop"
    cp "$desktop" "$XDG_DATA_HOME/applications/$name"
    for scheme in dash pay dashwallet dashpay dash-key; do
      xdg-mime default "$name" "x-scheme-handler/$scheme"
      [[ $(xdg-mime query default "x-scheme-handler/$scheme") == "$name" ]] || fail "xdg-mime did not take $name for $scheme"
    done
    export PATH="$root/usr/bin:$PATH"
    exe="$root/usr/bin/$(sed -n 's/^Exec=\([^ ]*\).*/\1/p' "$desktop")"
    # In the background: without a desktop environment xdg-open runs the app in the foreground,
    # which for a cold start lasts until it is stopped. Its output joins the scanned logs.
    open_link() { step "opening a ${1%%:*}: link"; xdg-open "$1" >> "$out/app-os.log" 2>&1 & }
    ;;
  macos)
    apps="$HOME/Applications"
    mkdir -p "$apps"
    rm -rf "$apps/DashPay Desktop.app"
    step "copying and registering $bundle"
    ditto "$bundle" "$apps/DashPay Desktop.app"
    plist="$apps/DashPay Desktop.app/Contents/Info.plist"
    cp "$plist" "$out/"
    for scheme in dash pay dashwallet dashpay dash-key; do
      plutil -extract CFBundleURLTypes json -o - "$plist" | grep -q "\"$scheme\"" || fail "Info.plist does not claim $scheme"
    done
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$apps/DashPay Desktop.app"
    exe="$apps/DashPay Desktop.app/Contents/MacOS/dashpay-desktop"
    open_link() { step "opening a ${1%%:*}: link"; open "$1"; }
    ;;
  windows)
    step "installing $bundle silently"
    "$bundle" //S
    # NSIS installs per user by default, into %LOCALAPPDATA%\<productName>.
    exe="$(cygpath -u "$LOCALAPPDATA")/DashPay Desktop/dashpay-desktop.exe"
    [[ -f "$exe" ]] || fail "the installer put no $exe"
    for scheme in dash pay dashwallet dashpay dash-key; do
      reg query "HKCU\\Software\\Classes\\$scheme\\shell\\open\\command" //ve | tee -a "$out/registry.txt" | grep -qi 'dashpay-desktop.exe" "%1"' \
        || fail "HKCU\\Software\\Classes\\$scheme does not open dashpay-desktop.exe with the link"
    done
    # Not `cmd /c start`: Git Bash does not quote an argument without spaces, so cmd would
    # split the link at `&`. The URL handler takes the rest of its command line as is.
    open_link() { step "opening a ${1%%:*}: link"; rundll32 url.dll,FileProtocolHandler "$1"; }
    ;;
  *)
    echo "unknown OS $os" >&2
    exit 2
    ;;
esac

# The first launch: a link argument, as when a click starts the app. The data root is new, so
# the network has no wallet: a payment or contact link is kept in the link stash for after
# onboarding (`routed saved`, DP5-01 D2), and an invitation always is (`routed invitation`).
step "first launch"
"$exe" "${CHAIN[@]}" --selftest-link-trace "$trace" "dash:$ADDRESS?amount=0.5&label=Launch" > "$out/app.log" 2>&1 &
app_pid=$!
expect "received launch dash"
expect "routed saved"
expect "routed ready"

# A running app: the OS hands each link to it (macOS: an Apple Event; Linux and Windows: a
# second launch that forwards it and exits).
source=forwarded
[[ "$os" != macos ]] || source=opened
open_link "pay:$ADDRESS?label=Second"
expect "received $source pay"
expect "routed saved" 2
open_link "dashpay://user?id=$IDENTITY&username=bob"
expect "received $source dashpay"
expect "routed saved" 3
open_link "dashpay://invite?du=alice&pk=cDeepLinksPlantedKey&assetlocktx=00&islock=00"
expect "received $source dashpay" 2
expect "routed invitation"
open_link "dashwallet://scanqr"
expect "received $source dashwallet"
expect "routed scanQr"
# An App Connect sign-in request (F24): routed to its sheet by link id, never with its text.
CONNECT_R=AgPfC_HerGbuN861rY69hsYlvTr86ch45cUruykqqMZpLZwt86HkjsCsihrV0xDcs6M1oSZT921FTWzp4TaiFUxzCkRhc2ggRm9yZ2UCMgICVl0Y8ypVxY3H5lh-cDQ8B56Dj0FohI1Ap2rUOC2C1GcAAAAF0h26AAAAAaTHOvh4AxCmmxtPZmaBRT3sNzRmelqyBggAAAGhKEJcAA
KEY_LINK='dash-key:2fAANHHASdojyjV9Sqa2wf2nwZE8kLLqmeHpZWa8sBfaGsddVqyMG2ZVte7xJkTKsXvmFYbXzXbNnMo7bJQBxNcf79N8YWi7pLKyb39Rqv6b1KUmxw9UeJGYz2CV9hFGNUQtcyMYVq2Fg6vAxtxpYays61H8gLMcWqaG8TfgGA3H7setGAYiBsM5YmdZgeuCdGAHSwfNfav5cfFjXNDkPWv37UNSgFxj6o58jfXc3kCLKqLJtc5ZPjm1thEGYxK8HVYBi8fRQeEVy76n27DXGrVTyHz94CfJRuMnH76xGYbMgeuvurxjJMLrQgWUu53cjocYyzzNWdJrgs2D5?n=d&v=2&cb=https%3A%2F%2Fyap.pr%2Fconnect%3Fr%3Dd77dc0da9df83a47755a15c42c5d9db9d7a7fd62'
open_link "dashpay://connect?v=2&n=t&r=$CONNECT_R&cb=https%3A%2F%2Fapp.example%2Fconnect"
expect "received $source dashpay" 3
expect "routed appConnect"
open_link "$KEY_LINK"
expect "received $source dash-key"
expect "routed appConnect" 2
# A link the wallet reads but refuses (the address is not a regtest one) is still routed.
open_link "dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg"
expect "routed rejected payment invalidAddress"

kill -0 "$app_pid" 2>/dev/null || fail "the app is no longer running"

# The app not running: the OS starts it to open a sign-in request, as a click on a site's
# "Open in DashPay" does. The launch has no options, so the trace comes from the environment
# (macOS: launchd's, which LaunchServices launches take). The first launch was pinned to regtest
# and saved no network choice, so this one would be a first run: Welcome asks for the network and
# the link waits in the shell's queue for that choice (#1867; dw-app's
# a_first_run_link_waits_for_the_network_choice). A returning user has a choice saved, here
# mainnet in network.json (the format dw_engine::network_choice::write_network_choice writes);
# its network opens and a request is routed on any network.
stop_app
app_pid=
case "$os" in
  linux) data_root="$XDG_DATA_HOME/org.dash.wallet.desktop" ;;
  macos) data_root="$HOME/Library/Application Support/org.dash.wallet.desktop" ;;
  windows) data_root="$(cygpath -u "$APPDATA")/org.dash.wallet.desktop" ;;
esac
# The first launch's regtest folder: the root the OS-started launch opens too.
[[ -d "$data_root/regtest" ]] || fail "no regtest folder in $data_root: not the app's default data root"
step "saving the network choice (mainnet)"
printf '{\n  "network": "mainnet"\n}\n' > "$data_root/network.json"
case "$os" in
  macos) launchctl setenv DW_SELFTEST_LINK_TRACE "$trace" ;;
  *) export DW_SELFTEST_LINK_TRACE="$trace" ;;
esac
step "cold start through the OS"
cold_link="dashpay://connect?v=2&n=t&r=$CONNECT_R&cb=https%3A%2F%2Fapp.example%2Fconnect"
open_link "$cold_link"
cold_start() {
  # macOS hands the link over as an Apple Event, after three while the app ran.
  if [[ "$os" == macos ]]; then expect "received opened dashpay" 4; else expect "received launch dashpay"; fi
  expect "routed appConnect" 3
  expect "routed ready" 2
}
cold_start
stop_os_started "$exe"
case "$os" in
  macos) launchctl unsetenv DW_SELFTEST_LINK_TRACE ;;
  *) unset DW_SELFTEST_LINK_TRACE ;;
esac

# An AppImage (U-01 D26): nothing is registered until the app runs, which then claims each
# scheme that has no handler, for its own file. A stand-in runs the extracted binary with
# $APPIMAGE and $APPDIR set, as the AppImage runtime does, and with a `--` before the arguments,
# as its AppRun does from the bundled `Exec=dashpay-desktop -- %u`; its path has a space and a `$`, so the
# entry runs it through a plain symlink. A handler the user chose (pay:) and one an installed
# app's entry declares (dash:, a system mimeinfo.cache) are left alone.
if [[ "$os" == linux ]]; then
  system="$work/system-share"
  export XDG_DATA_HOME="$work/appimage-share" XDG_CONFIG_HOME="$work/appimage-config" XDG_DATA_DIRS="$system:/usr/share"
  mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME" "$system/applications"
  printf '[Desktop Entry]\nType=Application\nName=Other\nExec=true %%u\nMimeType=x-scheme-handler/pay;\n' \
    > "$XDG_DATA_HOME/applications/other-wallet.desktop"
  xdg-mime default other-wallet.desktop x-scheme-handler/pay
  printf '[Desktop Entry]\nType=Application\nName=Installed\nExec=true %%u\nMimeType=x-scheme-handler/dash;\n' \
    > "$system/applications/installed-wallet.desktop"
  printf '[MIME Cache]\nx-scheme-handler/dash=installed-wallet.desktop;\n' > "$system/applications/mimeinfo.cache"
  [[ $(xdg-mime query default x-scheme-handler/dash) == installed-wallet.desktop ]] || fail "the installed entry does not handle dash:"
  for scheme in dashwallet dashpay dash-key; do
    [[ -z $(xdg-mime query default "x-scheme-handler/$scheme") ]] || fail "x-scheme-handler/$scheme has a handler before the AppImage runs"
  done
  appimage="$work/My Apps/Dash \$Wallet.AppImage"
  mkdir -p "$work/My Apps"
  printf '#!/bin/sh\nexec "%s" -- "$@"\n' "$exe" > "$appimage"
  chmod +x "$appimage"
  step "AppImage launch"
  # The bundle's GTK hook (linuxdeploy-plugin-gtk) puts its own share/ first, whose
  # `dashpay-desktop.desktop` declares every scheme: the app must look past it.
  APPIMAGE="$appimage" APPDIR="$root" XDG_DATA_DIRS="$root/usr/share:$XDG_DATA_DIRS" "$appimage" "${CHAIN[@]}" --selftest-link-trace "$trace" > "$out/app-appimage.log" 2>&1 &
  app_pid=$!
  expect "routed ready" 3
  waited=0
  until [[ $(xdg-mime query default x-scheme-handler/dashpay) == dashpay-desktop-appimage.desktop ]]; do
    ((waited++ < TIMEOUT)) || fail "the AppImage did not claim dashpay:"
    sleep 1
  done
  entry="$XDG_DATA_HOME/applications/dashpay-desktop-appimage.desktop"
  cp "$entry" "$out/"
  grep -qxF "Exec=$XDG_DATA_HOME/applications/.dashpay-desktop.AppImage -- %u" "$entry" || fail "the entry does not end options before the AppImage's link: $(grep '^Exec=' "$entry")"
  grep -qxF "MimeType=x-scheme-handler/dashwallet;x-scheme-handler/dashpay;x-scheme-handler/dash-key;" "$entry" || fail "the entry claims $(grep '^MimeType=' "$entry")"
  icon="$XDG_DATA_HOME/icons/hicolor/256x256/apps/dashpay-desktop-appimage.png"
  grep -qxF "Icon=$icon" "$entry" || fail "the entry shows $(grep '^Icon=' "$entry")"
  [[ -s $icon ]] || fail "the AppImage did not write its icon"
  grep -qxF "StartupWMClass=dashpay-desktop" "$entry" || fail "the entry matches $(grep '^StartupWMClass=' "$entry")"
  [[ $(xdg-mime query default x-scheme-handler/dashwallet) == dashpay-desktop-appimage.desktop ]] || fail "the AppImage did not claim dashwallet:"
  [[ $(xdg-mime query default x-scheme-handler/dash-key) == dashpay-desktop-appimage.desktop ]] || fail "the AppImage did not claim dash-key:"
  [[ $(xdg-mime query default x-scheme-handler/pay) == other-wallet.desktop ]] || fail "the AppImage took pay: from the user's handler"
  [[ $(xdg-mime query default x-scheme-handler/dash) == installed-wallet.desktop ]] || fail "the AppImage took dash: from the installed app"
  open_link "dashpay://connect?v=2&n=t&r=$CONNECT_R&cb=https%3A%2F%2Fapp.example%2Fconnect"
  expect "received forwarded dashpay" 4
  expect "routed appConnect" 4
  open_link "$KEY_LINK"
  expect "received forwarded dash-key"
  expect "routed appConnect" 5
  open_link "dashwallet://scanqr"
  expect "received forwarded dashwallet" 2
  expect "routed scanQr" 2
  stop_app
fi

# DP5-01 D14: no link text in the trace or the app's logs.
for secret in "$ADDRESS" "$IDENTITY" cDeepLinksPlantedKey "$CONNECT_R" app.example; do
  ! grep -qF -- "$secret" "$trace" "$out"/app*.log || fail "a log carries $secret"
done
echo "deep-links: PASS ($os)"
