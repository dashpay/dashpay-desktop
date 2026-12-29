#!/usr/bin/env bash
# GitHub Actions (release.yml): build the pinned WebKitGTK on Ubuntu 22.04 for the AppImage (#2160).
#
#   ci/github/webkitgtk-build.sh version                 print the pinned version
#   ci/github/webkitgtk-build.sh cache-key               print the deterministic cache key for pinned inputs
#   ci/github/webkitgtk-build.sh fetch OUT               download the tarball to OUT, checked by SHA-256
#   ci/github/webkitgtk-build.sh deb-src SOURCES_LIST     print a deb-src line for each Ubuntu archive deb line
#   ci/github/webkitgtk-build.sh build OUT.tar           build it and pack its /usr install tree in OUT.tar
#   ci/github/webkitgtk-build.sh check-stage DIR         DIR holds that tree: the pinned version, glibc 2.35 at most
#   ci/github/webkitgtk-build.sh verify-tar TAR          check tar safety and check-stage on a packed /usr tree
#   ci/github/webkitgtk-build.sh check-appimage APPIMAGE TAR
#       every WebKitGTK file the AppImage bundles is the one in TAR (by GNU build-id), and the core four are there
#   ci/github/webkitgtk-build.sh check-symbols BINARY LIB...
#       every webkit_/jsc_ function BINARY imports is defined in one of LIB (22.04's own WebKitGTK)
#
# The release's linux job runs on ubuntu-22.04 for the glibc 2.35 floor (#2155), and 22.04's own
# WebKitGTK is 2.50.4 (January 2026, about 67 fixed CVEs behind). A WebKitGTK built for a newer
# Ubuntu needs newer glibc symbols (24.04's 2.52.6 needs GLIBC_2.38), so the pinned upstream
# tarball is built on 22.04 itself, with 22.04's gcc-12, in a release job of its own (no Actions
# cache, as in every release job). Features whose libraries 22.04 lacks or has too old stay off:
# speech synthesis (flite), JPEG XL, AVIF and libbacktrace. The app's web view loads only its own
# files and PNGs re-encoded in Rust, so no page it shows uses them. GObject introspection and the
# WebDriver are off too: the AppImage bundles neither, and they lengthen the build.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck disable=SC1090,SC1091
source "${DW_WEBKIT_PIN:-$here/webkitgtk.pin}"
[[ "${WEBKITGTK_VERSION:-}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
  { echo "::error::webkitgtk-build: bad WEBKITGTK_VERSION '${WEBKITGTK_VERSION:-}' in the pin" >&2; exit 1; }
[[ "${WEBKITGTK_SHA256:-}" =~ ^[0-9a-f]{64}$ ]] ||
  { echo "::error::webkitgtk-build: bad WEBKITGTK_SHA256 in the pin" >&2; exit 1; }
[[ "${WEBKITGTK_URL:-}" == "https://webkitgtk.org/releases/webkitgtk-$WEBKITGTK_VERSION.tar.xz" ]] ||
  { echo "::error::webkitgtk-build: WEBKITGTK_URL is not webkitgtk.org's webkitgtk-$WEBKITGTK_VERSION.tar.xz" >&2; exit 1; }

usage="usage: webkitgtk-build.sh version | cache-key | fetch OUT | deb-src SOURCES_LIST | build OUT.tar | check-stage DIR | verify-tar TAR | check-appimage APPIMAGE TAR | check-symbols BINARY LIB..."
build_id() { readelf -n "$1" 2> /dev/null | sed -n 's/.*Build ID: //p' | head -n 1; }
is_elf() { [[ -f "$1" && "$(head -c 4 "$1" | od -An -c | tr -d ' ')" == '177ELF' ]]; }
file_sha256() { python3 -I -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$1"; }

case "${1:-}" in
  version)
    echo "$WEBKITGTK_VERSION"
    ;;

  cache-key)
    pin_file=${DW_WEBKIT_PIN:-$here/webkitgtk.pin}
    script_file=${DW_WEBKIT_BUILD_SCRIPT:-$here/webkitgtk-build.sh}
    patch_file=${DW_WEBKIT_PATCH:-$here/webkitgtk-gcc12-angle.patch}
    for req in "$pin_file" "$script_file" "$patch_file"; do
      [[ -f "$req" ]] || { echo "::error::webkitgtk-build: missing input $req" >&2; exit 1; }
    done
    digest=$(python3 -I -c '
import hashlib, sys
payload = (
    "target=linux-x86_64-ubuntu-22.04-glibc-2.35\n"
    f"pin={sys.argv[1]}\n"
    f"script={sys.argv[2]}\n"
    f"patch={sys.argv[3]}\n"
).encode("utf-8")
print(hashlib.sha256(payload).hexdigest())
' "$(file_sha256 "$pin_file")" "$(file_sha256 "$script_file")" "$(file_sha256 "$patch_file")")
    echo "webkitgtk-jammy-${WEBKITGTK_VERSION}-${digest:0:16}"
    ;;

  fetch)
    out=${2:?$usage}
    url=${DW_WEBKIT_TARBALL_URL:-$WEBKITGTK_URL}
    mkdir -p "$(dirname "$out")"
    curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 --connect-timeout 30 --max-time 600 --retry-max-time 1800 -o "$out.part" "$url"
    actual=$(sha256sum < "$out.part" | cut -d' ' -f1)
    if [[ "$actual" != "$WEBKITGTK_SHA256" ]]; then
      echo "::error::webkitgtk-build: webkitgtk-$WEBKITGTK_VERSION.tar.xz from $url has SHA-256 $actual, pinned $WEBKITGTK_SHA256" >&2
      rm -f "$out.part"
      exit 1
    fi
    mv "$out.part" "$out"
    echo "webkitgtk-build: webkitgtk-$WEBKITGTK_VERSION.tar.xz, SHA-256 $actual as pinned"
    ;;

  check-stage)
    stage=${2:?$usage}
    pc=$(find "$stage" -name 'webkit2gtk-4.1.pc' -print -quit)
    [[ -n "$pc" ]] || { echo "::error::webkitgtk-build: no webkit2gtk-4.1.pc under $stage" >&2; exit 1; }
    got=$(sed -n 's/^Version: //p' "$pc" | head -n 1)
    [[ "$got" == "$WEBKITGTK_VERSION" ]] ||
      { echo "::error::webkitgtk-build: the built WebKitGTK is $got, pinned $WEBKITGTK_VERSION" >&2; exit 1; }
    for name in libwebkit2gtk-4.1.so.0 libjavascriptcoregtk-4.1.so.0 WebKitWebProcess WebKitNetworkProcess; do
      [[ -n "$(find "$stage" -name "$name" -print -quit)" ]] || { echo "::error::webkitgtk-build: no $name under $stage" >&2; exit 1; }
    done
    "$here/linux-glibc-floor.sh" 2.35 "$stage"
    echo "webkitgtk-build: built WebKitGTK $got, glibc 2.35 at most"
    ;;

  verify-tar)
    tarball=${2:?$usage}
    [[ -f "$tarball" ]] || { echo "::error::webkitgtk-build: missing tar $tarball" >&2; exit 1; }
    python3 -I - "$tarball" <<'PY'
import posixpath, sys, tarfile

def norm_rel(p: str) -> str:
    while p.startswith("./"):
        p = p[2:]
    return p.rstrip("/")

with tarfile.open(sys.argv[1], "r:*") as tf:
    members = tf.getmembers()
    if not members:
        sys.exit("::error::webkitgtk-build: empty tar archive")
    for m in members:
        name = m.name
        if name.startswith("/") or ".." in name.split("/"):
            sys.exit(f"::error::webkitgtk-build: unsafe tar path: {name}")
        rel = norm_rel(name)
        if rel in ("", "."):
            if not m.isdir():
                sys.exit(f"::error::webkitgtk-build: non-directory root entry: {name}")
            continue
        if rel != "usr" and not rel.startswith("usr/"):
            sys.exit(f"::error::webkitgtk-build: tar path outside usr/: {name}")
        if not (m.isfile() or m.isdir() or m.issym() or m.islnk()):
            sys.exit(f"::error::webkitgtk-build: disallowed tar entry type: {name}")
        if m.issym() or m.islnk():
            target = m.linkname
            if not target:
                sys.exit(f"::error::webkitgtk-build: empty link target: {name}")
            if m.islnk():
                if target.startswith("/") or ".." in target.split("/"):
                    sys.exit(f"::error::webkitgtk-build: unsafe hardlink target {target} for {name}")
                trel = norm_rel(target)
                if trel != "usr" and not trel.startswith("usr/"):
                    sys.exit(f"::error::webkitgtk-build: hardlink outside usr/: {name} -> {target}")
            else:
                if target.startswith("/"):
                    resolved = posixpath.normpath(target)
                else:
                    resolved = posixpath.normpath(posixpath.join("/", posixpath.dirname(rel), target))
                if resolved != "/usr" and not resolved.startswith("/usr/"):
                    sys.exit(f"::error::webkitgtk-build: symlink escapes /usr: {name} -> {target}")
PY
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    mkdir "$work/stage"
    tar -xf "$tarball" -C "$work/stage"
    "$0" check-stage "$work/stage"
    ;;

  check-appimage)
    appimage=${2:?$usage}
    tarball=${3:?$usage}
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    mkdir "$work/stage"
    tar -xf "$tarball" -C "$work/stage"
    # Build-ids of the pinned build's ELF files, by every name they go by (sonames are symlinks).
    declare -A pinned=()
    while IFS= read -r -d '' f; do
      real=$(readlink -f "$f")
      is_elf "$real" || continue
      id=$(build_id "$real")
      [[ -n "$id" ]] || { echo "::error::webkitgtk-build: ${f#"$work/stage"} in $tarball has no GNU build-id" >&2; exit 1; }
      pinned[$(basename "$f")]=$id
    done < <(find "$work/stage" \( -type f -o -type l \) -print0)
    abs=$(cd "$(dirname "$appimage")" && pwd)/$(basename "$appimage")
    (cd "$work" && "$abs" --appimage-extract > /dev/null)
    declare -A seen=()
    status=0
    while IFS= read -r -d '' f; do
      name=$(basename "$f")
      if [[ -z "${pinned[$name]:-}" ]]; then
        case "$f" in
          */webkit2gtk-4.1/* | */libwebkit2gtk-4.1.* | */libjavascriptcoregtk-4.1.*)
            echo "::error::webkitgtk-build: $(basename "$appimage") bundles ${f#"$work/squashfs-root/"}, which the pinned build does not install" >&2
            status=1 ;;
        esac
        continue
      fi
      id=$(build_id "$f")
      if [[ "$id" != "${pinned[$name]}" ]]; then
        echo "::error::webkitgtk-build: $(basename "$appimage") bundles ${f#"$work/squashfs-root/"} with build-id ${id:-none}, not the pinned build's ${pinned[$name]}" >&2
        status=1
      fi
      seen[$name]=1
    done < <(find "$work/squashfs-root" -type f -print0)
    for name in libwebkit2gtk-4.1.so.0 libjavascriptcoregtk-4.1.so.0 WebKitWebProcess WebKitNetworkProcess; do
      [[ -n "${seen[$name]:-}" ]] || { echo "::error::webkitgtk-build: $(basename "$appimage") bundles no $name" >&2; status=1; }
    done
    [[ $status -eq 0 ]] || exit 1
    echo "webkitgtk-build: $(basename "$appimage") bundles WebKitGTK $WEBKITGTK_VERSION: ${#seen[@]} files are the pinned build's (${!seen[*]}); libwebkit2gtk-4.1.so.0 build-id ${pinned[libwebkit2gtk-4.1.so.0]}"
    ;;

  check-symbols)
    binary=${2:?$usage}
    shift 2
    [[ $# -gt 0 ]] || { echo "$usage" >&2; exit 2; }
    imports=$(nm -D --undefined-only "$binary" | awk '{print $NF}' | sed 's/@.*//' | grep -E '^(webkit|jsc)_' | sort -u || true)
    [[ -n "$imports" ]] || { echo "::error::webkitgtk-build: $binary imports no webkit_ or jsc_ function" >&2; exit 1; }
    defined=$(for lib in "$@"; do nm -D --defined-only "$lib" | awk '{print $NF}' | sed 's/@.*//'; done | sort -u)
    missing=$(comm -23 <(printf '%s\n' "$imports") <(printf '%s\n' "$defined"))
    if [[ -n "$missing" ]]; then
      echo "::error::webkitgtk-build: $binary imports WebKitGTK functions the given libraries lack: $(tr '\n' ' ' <<< "$missing")" >&2
      exit 1
    fi
    echo "webkitgtk-build: all $(wc -l <<< "$imports") webkit_/jsc_ functions $(basename "$binary") imports are in $(for lib in "$@"; do basename "$lib"; done | tr '\n' ' ')"
    ;;

  deb-src)
    sources=${2:?$usage}
    lines=$(sed -nE 's@^deb (\[[^]]*\] )?((mirror\+file:|https?://)[^ ]*)( .*)$@deb-src \1\2\4@p' "$sources" |
      grep -E '^deb-src (\[[^]]*\] )?(mirror\+file:/etc/apt/apt-mirrors\.txt|https?://([a-z0-9.-]+\.)?(archive|security)\.ubuntu\.com/ubuntu/?) ' || true)
    [[ -n "$lines" ]] || { echo "::error::webkitgtk-build: no Ubuntu archive deb line in $sources" >&2; exit 1; }
    printf '%s\n' "$lines"
    ;;

  build)
    outtar=${2:?$usage}
    [[ "$(uname -s)/$(uname -m)" == Linux/x86_64 ]] ||
      { echo "::error::webkitgtk-build: builds only on Linux x86_64 (the ubuntu-22.04 runner)" >&2; exit 1; }
    [[ "$(getconf GNU_LIBC_VERSION)" == "glibc 2.35" ]] ||
      { echo "::error::webkitgtk-build: build on glibc 2.35 (ubuntu-22.04) so the floor holds, not $(getconf GNU_LIBC_VERSION)" >&2; exit 1; }
    sudo=()
    [[ $EUID -eq 0 ]] || sudo=(sudo)
    export DEBIAN_FRONTEND=noninteractive
    # apt-get build-dep needs source indices, which 22.04 does not enable: a deb-src line for each
    # Ubuntu archive line already there, so the runner's own mirror serves them.
    src_lines=$("$0" deb-src /etc/apt/sources.list)
    printf '%s\n' "$src_lines" | "${sudo[@]}" tee /etc/apt/sources.list.d/dw-webkitgtk-src.list
    # As in linux-host-deps.sh: packages.microsoft.com, a source the runner image adds, has answered
    # 403, and apt-get update fails on any source it cannot read. Nothing here comes from it.
    for part in /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources; do
      if [[ -f "$part" ]] && grep -q 'packages[.]microsoft[.]com' "$part"; then "${sudo[@]}" rm -f "$part"; fi
    done
    apt_opts=(-o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30)
    for attempt in 1 2 3; do
      if "${sudo[@]}" timeout 300 apt-get "${apt_opts[@]}" update -qq &&
        "${sudo[@]}" timeout 1200 apt-get "${apt_opts[@]}" build-dep -y -qq webkit2gtk &&
        "${sudo[@]}" timeout 600 apt-get "${apt_opts[@]}" install -y -qq --no-install-recommends \
          gcc-12 g++-12 cmake ninja-build ruby perl curl xz-utils pkg-config patch; then
        break
      fi
      [[ $attempt -lt 3 ]] || { echo "::error::webkitgtk-build: apt failed three times" >&2; exit 1; }
      echo "webkitgtk-build: apt attempt $attempt failed; retrying" >&2
      sleep 30
    done

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    "$0" fetch "$work/webkitgtk.tar.xz"
    tar -xf "$work/webkitgtk.tar.xz" -C "$work"
    src="$work/webkitgtk-$WEBKITGTK_VERSION"
    patch -d "$src" -p1 < "$here/webkitgtk-gcc12-angle.patch"
    # The same install layout as 22.04's own packages: the AppImage bundler copies the helper
    # processes from /usr/lib/x86_64-linux-gnu/webkit2gtk-4.1.
    CC=gcc-12 CXX=g++-12 cmake -S "$src" -B "$work/build" -G Ninja \
      -DCMAKE_BUILD_TYPE=Release -DPORT=GTK -DUSE_GTK4=OFF \
      -DCMAKE_INSTALL_PREFIX=/usr -DCMAKE_INSTALL_LIBDIR=lib/x86_64-linux-gnu \
      -DCMAKE_INSTALL_LIBEXECDIR=lib/x86_64-linux-gnu -DCMAKE_INSTALL_SYSCONFDIR=/etc \
      -DENABLE_MINIBROWSER=OFF -DENABLE_DOCUMENTATION=OFF -DENABLE_INTROSPECTION=OFF -DENABLE_WEBDRIVER=OFF \
      -DENABLE_SPEECH_SYNTHESIS=OFF -DUSE_JPEGXL=OFF -DUSE_AVIF=OFF -DUSE_LIBBACKTRACE=OFF
    jobs=${DW_WEBKIT_JOBS:-$(nproc)}
    echo "webkitgtk-build: building WebKitGTK $WEBKITGTK_VERSION with $(g++-12 --version | head -n 1), -j$jobs"
    cmake --build "$work/build" -j "$jobs"
    DESTDIR="$work/stage" cmake --install "$work/build" > /dev/null
    "$0" check-stage "$work/stage"
    mkdir -p "$(dirname "$outtar")"
    tar -cf "$outtar" -C "$work/stage" usr
    echo "webkitgtk-build: WebKitGTK $WEBKITGTK_VERSION packed in $outtar ($(du -h "$outtar" | cut -f1))"
    ;;

  *)
    echo "$usage" >&2
    exit 2
    ;;
esac
