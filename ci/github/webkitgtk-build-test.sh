#!/usr/bin/env bash
# Tests ci/github/webkitgtk-build.sh's pin, fetch, check-stage, check-appimage and check-symbols
# with local stand-ins. Nothing is downloaded and no WebKitGTK is built.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
script=$here/webkitgtk-build.sh
fail() { echo "webkitgtk-build-test: $*" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The committed pin: 2.52.6 or newer (the CVE fixes #2160 asks for).
version=$("$script" version) || fail "version failed"
[[ "$(printf '%s\n%s\n' 2.52.6 "$version" | sort -V | head -n 1)" == 2.52.6 ]] || fail "pinned version $version is older than 2.52.6"

# fetch: the pinned bytes pass; other bytes fail on the SHA-256 and leave nothing behind.
printf 'stand-in tarball\n' > "$work/fake.tar.xz"
sha=$(sha256sum < "$work/fake.tar.xz" | cut -d' ' -f1)
pin() { printf 'WEBKITGTK_VERSION=%s\nWEBKITGTK_URL=%s\nWEBKITGTK_SHA256=%s\n' "$1" "$2" "$3" > "$work/test.pin"; }
pin 2.54.5 https://webkitgtk.org/releases/webkitgtk-2.54.5.tar.xz "$sha"
export DW_WEBKIT_PIN=$work/test.pin DW_WEBKIT_TARBALL_URL=file://$work/fake.tar.xz
"$script" fetch "$work/got.tar.xz" > /dev/null || fail "fetch of the pinned bytes failed"
cmp -s "$work/fake.tar.xz" "$work/got.tar.xz" || fail "fetch wrote other bytes"
printf 'other bytes\n' > "$work/fake.tar.xz"
if "$script" fetch "$work/bad.tar.xz" > /dev/null 2>&1; then fail "fetch accepted bytes whose SHA-256 is not the pin's"; fi
[[ ! -e "$work/bad.tar.xz" && ! -e "$work/bad.tar.xz.part" ]] || fail "a failed fetch left a file behind"
# A pin whose URL is not webkitgtk.org's tarball of its version is refused, as is a malformed one.
pin 2.54.5 https://webkitgtk.org/releases/webkitgtk-2.50.4.tar.xz "$sha"
if "$script" version > /dev/null 2>&1; then fail "a pin whose URL names another version passed"; fi
pin 2.54.5 https://example.invalid/webkitgtk-2.54.5.tar.xz "$sha"
if "$script" version > /dev/null 2>&1; then fail "a pin whose URL is not webkitgtk.org passed"; fi
pin 2.54.5 https://webkitgtk.org/releases/webkitgtk-2.54.5.tar.xz "${sha:0:63}"
if "$script" version > /dev/null 2>&1; then fail "a pin with a short SHA-256 passed"; fi
unset DW_WEBKIT_PIN DW_WEBKIT_TARBALL_URL

# deb-src: one line per Ubuntu archive deb line, on the runner image's mirror list and on the
# plain archive; commented lines and other sources are left out.
cat > "$work/sources.list" <<'EOF'
deb mirror+file:/etc/apt/apt-mirrors.txt jammy main restricted
deb mirror+file:/etc/apt/apt-mirrors.txt jammy-updates universe
# deb http://archive.ubuntu.com/ubuntu/ jammy multiverse
deb [arch=amd64] http://archive.ubuntu.com/ubuntu/ jammy-backports main
deb http://azure.archive.ubuntu.com/ubuntu/ jammy-security main
deb http://security.ubuntu.com/ubuntu jammy-security universe
deb http://archive.canonical.com/ubuntu jammy partner
deb https://packages.microsoft.com/ubuntu/22.04/prod jammy main
EOF
got=$("$script" deb-src "$work/sources.list") || fail "deb-src failed"
want='deb-src mirror+file:/etc/apt/apt-mirrors.txt jammy main restricted
deb-src mirror+file:/etc/apt/apt-mirrors.txt jammy-updates universe
deb-src [arch=amd64] http://archive.ubuntu.com/ubuntu/ jammy-backports main
deb-src http://azure.archive.ubuntu.com/ubuntu/ jammy-security main
deb-src http://security.ubuntu.com/ubuntu jammy-security universe'
[[ "$got" == "$want" ]] || fail "deb-src printed: $got"
printf 'deb https://packages.microsoft.com/ubuntu/22.04/prod jammy main\n' > "$work/sources.list"
if "$script" deb-src "$work/sources.list" > /dev/null 2>&1; then fail "deb-src passed with no Ubuntu archive line"; fi

# A stand-in install tree: the two libraries (real files behind soname symlinks) and the two
# helper processes, each a distinct ELF file with its own build-id.
lib=$work/stage/usr/lib/x86_64-linux-gnu
mkdir -p "$lib/pkgconfig" "$lib/webkit2gtk-4.1"
n=0
elf() { n=$((n + 1)); printf '#include <stdio.h>\nint dw_stand_in_%d(void) { return puts("%d"); }\n' "$n" "$n" > "$work/s$n.c"; cc -shared -fPIC -Wl,--build-id -o "$1" "$work/s$n.c" || fail "cc failed"; }
elf "$lib/libwebkit2gtk-4.1.so.0.20.5"
ln -s libwebkit2gtk-4.1.so.0.20.5 "$lib/libwebkit2gtk-4.1.so.0"
elf "$lib/libjavascriptcoregtk-4.1.so.0.10.5"
ln -s libjavascriptcoregtk-4.1.so.0.10.5 "$lib/libjavascriptcoregtk-4.1.so.0"
elf "$lib/webkit2gtk-4.1/WebKitWebProcess"
elf "$lib/webkit2gtk-4.1/WebKitNetworkProcess"
printf 'Version: %s\n' "$version" > "$lib/pkgconfig/webkit2gtk-4.1.pc"

# check-stage: passes at the pinned version, fails at another, and fails on an unreadable ELF file.
"$script" check-stage "$work/stage" > /dev/null || fail "check-stage failed on the pinned version"
printf 'Version: 2.50.4\n' > "$lib/pkgconfig/webkit2gtk-4.1.pc"
if "$script" check-stage "$work/stage" > /dev/null 2>&1; then fail "check-stage passed on WebKitGTK 2.50.4"; fi
printf 'Version: %s\n' "$version" > "$lib/pkgconfig/webkit2gtk-4.1.pc"
printf '\177ELFjunk' > "$lib/junk.so"
if "$script" check-stage "$work/stage" > /dev/null 2>&1; then fail "check-stage passed with an unreadable ELF file"; fi
rm "$lib/junk.so"
tar -cf "$work/pinned.tar" -C "$work/stage" usr

# cache-key: deterministic and sensitive to pin, script, and patch changes.
key1=$("$script" cache-key) || fail "cache-key failed"
key2=$("$script" cache-key) || fail "second cache-key failed"
[[ "$key1" == "$key2" ]] || fail "cache-key is not deterministic: $key1 vs $key2"
[[ "$key1" =~ ^webkitgtk-jammy-${version//./\\.}-[0-9a-f]{16}$ ]] || fail "bad cache-key format: $key1"
cp "$here/webkitgtk-gcc12-angle.patch" "$work/alt.patch"
printf '\n# change\n' >> "$work/alt.patch"
key_patch=$(DW_WEBKIT_PATCH="$work/alt.patch" "$script" cache-key) || fail "cache-key with alt patch failed"
[[ "$key_patch" != "$key1" ]] || fail "cache-key ignored a patch change"
cp "$script" "$work/alt-build.sh"
printf '\n# change\n' >> "$work/alt-build.sh"
key_script=$(DW_WEBKIT_BUILD_SCRIPT="$work/alt-build.sh" "$script" cache-key) || fail "cache-key with alt script failed"
[[ "$key_script" != "$key1" ]] || fail "cache-key ignored a script change"

# verify-tar: accepts the packed /usr tree and rejects traversal, paths outside usr/, and escaping symlinks.
"$script" verify-tar "$work/pinned.tar" > /dev/null || fail "verify-tar failed on valid tar"
python3 -I - "$work/traversal.tar" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w") as tf:
    ti = tarfile.TarInfo("../escape")
    data = b"x"
    ti.size = len(data)
    tf.addfile(ti, io.BytesIO(data))
PY
if "$script" verify-tar "$work/traversal.tar" > /dev/null 2>&1; then fail "verify-tar accepted path traversal"; fi
python3 -I - "$work/outside.tar" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w") as tf:
    ti = tarfile.TarInfo("etc/evil")
    data = b"x"
    ti.size = len(data)
    tf.addfile(ti, io.BytesIO(data))
PY
if "$script" verify-tar "$work/outside.tar" > /dev/null 2>&1; then fail "verify-tar accepted path outside usr/"; fi
python3 -I - "$work/symlink-escape.tar" <<'PY'
import sys, tarfile
with tarfile.open(sys.argv[1], "w") as tf:
    ti = tarfile.TarInfo("usr/lib/bad")
    ti.type = tarfile.SYMTYPE
    ti.linkname = "../../../etc/passwd"
    tf.addfile(ti)
PY
if "$script" verify-tar "$work/symlink-escape.tar" > /dev/null 2>&1; then fail "verify-tar accepted symlink escaping /usr"; fi

# check-appimage: a stand-in AppImage (an ELF file whose --appimage-extract copies the tree at
# $DW_FAKE_TREE into squashfs-root, following symlinks as a bundler does).
cat > "$work/fake.c" <<'EOF'
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
  if (argc > 1 && strcmp(argv[1], "--appimage-extract") == 0)
    return system("mkdir squashfs-root && cp -rL \"$DW_FAKE_TREE\" squashfs-root/usr") == 0 ? 0 : 1;
  return 1;
}
EOF
cc -o "$work/fake.AppImage" "$work/fake.c" || fail "cc could not build the stand-in AppImage"
appdir=$work/appdir
mkdir -p "$appdir/lib/webkit2gtk-4.1"
cp -L "$lib/libwebkit2gtk-4.1.so.0" "$lib/libjavascriptcoregtk-4.1.so.0" "$appdir/lib/"
cp "$lib"/webkit2gtk-4.1/WebKit*Process "$appdir/lib/webkit2gtk-4.1/"
export DW_FAKE_TREE=$appdir
out=$("$script" check-appimage "$work/fake.AppImage" "$work/pinned.tar" 2>&1) || fail "check-appimage failed on the pinned build: $out"
grep -q "bundles WebKitGTK $version: 4 files" <<< "$out" || fail "check-appimage did not report the four files: $out"
# The 22.04 library in place of the pinned one fails.
elf "$appdir/lib/libjavascriptcoregtk-4.1.so.0"
if out=$("$script" check-appimage "$work/fake.AppImage" "$work/pinned.tar" 2>&1); then
  fail "check-appimage passed with another libjavascriptcoregtk: $out"
fi
grep -q 'bundles usr/lib/libjavascriptcoregtk-4.1.so.0 with build-id' <<< "$out" || fail "the error does not name the library: $out"
cp -L "$lib/libjavascriptcoregtk-4.1.so.0" "$appdir/lib/"
# A WebKitGTK file the pinned build does not install (one left from 22.04's) fails.
elf "$appdir/lib/webkit2gtk-4.1/WebKitOldProcess"
if out=$("$script" check-appimage "$work/fake.AppImage" "$work/pinned.tar" 2>&1); then
  fail "check-appimage passed with a WebKitGTK file the pinned build lacks: $out"
fi
grep -q 'bundles usr/lib/webkit2gtk-4.1/WebKitOldProcess, which the pinned build does not install' <<< "$out" ||
  fail "the error does not name the stray file: $out"
rm "$appdir/lib/webkit2gtk-4.1/WebKitOldProcess"
# A missing helper process fails.
rm "$appdir/lib/webkit2gtk-4.1/WebKitNetworkProcess"
if out=$("$script" check-appimage "$work/fake.AppImage" "$work/pinned.tar" 2>&1); then
  fail "check-appimage passed without WebKitNetworkProcess: $out"
fi
grep -q 'bundles no WebKitNetworkProcess' <<< "$out" || fail "the error does not name the missing file: $out"

# check-symbols: a binary importing webkit_ functions the library defines passes; one more fails.
printf 'void webkit_a(void) {}\nvoid jsc_b(void) {}\n' > "$work/old.c"
cc -shared -fPIC -o "$work/libold.so" "$work/old.c" || fail "cc failed"
printf 'void webkit_a(void);\nvoid jsc_b(void);\nint main(void) { webkit_a(); jsc_b(); return 0; }\n' > "$work/app.c"
cc -o "$work/app" "$work/app.c" -L"$work" -lold || fail "cc failed"
out=$("$script" check-symbols "$work/app" "$work/libold.so" 2>&1) || fail "check-symbols failed: $out"
grep -q 'all 2 webkit_/jsc_ functions app imports' <<< "$out" || fail "check-symbols miscounted: $out"
printf 'void webkit_a(void) {}\nvoid jsc_b(void) {}\nvoid webkit_new(void) {}\n' > "$work/new.c"
cc -shared -fPIC -o "$work/libold.so" "$work/new.c" || fail "cc failed"
printf 'void webkit_a(void);\nvoid webkit_new(void);\nint main(void) { webkit_a(); webkit_new(); return 0; }\n' > "$work/app.c"
cc -o "$work/app" "$work/app.c" -L"$work" -lold || fail "cc failed"
cc -shared -fPIC -o "$work/libold.so" "$work/old.c" || fail "cc failed"
if out=$("$script" check-symbols "$work/app" "$work/libold.so" 2>&1); then fail "check-symbols passed on a function the library lacks: $out"; fi
grep -q 'lack: webkit_new' <<< "$out" || fail "the error does not name webkit_new: $out"

echo "webkitgtk-build-test: ok (pinned $version)"
