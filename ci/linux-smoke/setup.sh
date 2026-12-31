#!/usr/bin/env bash
# What flow.py needs on Ubuntu 24.04, beside the app's own packages (the .deb brings those): a display, a window manager, a
# session bus with a keyring, WebKitGTK's own WebDriver, and FUSE 2 for the AppImage.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt=(sudo DEBIAN_FRONTEND=noninteractive apt-get -qq -o Acquire::Retries=3 -o DPkg::Lock::Timeout=300)
"${apt[@]}" update
"${apt[@]}" install -y --no-install-recommends xvfb openbox webkit2gtk-driver dbus dbus-x11 gnome-keyring imagemagick xdotool \
  x11-utils libfuse2t64 fonts-dejavu-core systemd-coredump > /dev/null
