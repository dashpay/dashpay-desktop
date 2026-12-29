#!/usr/bin/env bash
# release.yml (android, android-sign): what a phone APK must be before it goes on.
#
#   ci/github/android-apk-check.sh APK VERSION unsigned|signed
#
# Package org.dash.wallet.mobile, versionName VERSION, versionCode from ci/github/mobile-version.sh, minSdk 29, one
# native ABI (arm64-v8a) whose libdw_app.so carries VERSION (the engine's DW_BUILD_VERSION), every 64-bit native
# library's ELF PT_LOAD segments 16 KB page-aligned (Android 15+ 16 KB devices), and either no signature at all
# (unsigned) or one that apksigner verifies with the v2 scheme (signed; its certificate is printed). Uses aapt2 and
# apksigner from ANDROID_BUILD_TOOLS (ci/github/android-sdk.sh).
set -euo pipefail

apk=${1:?usage: $0 APK VERSION unsigned|signed}
version=${2:?}
want=${3:?}
: "${ANDROID_BUILD_TOOLS:?run ci/github/android-sdk.sh first}"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
fail() { echo "::error::android-apk-check: $(basename "$apk"): $*" >&2; exit 1; }

code=$("$here/mobile-version.sh" code "$version")
badging=$("$ANDROID_BUILD_TOOLS/aapt2" dump badging "$apk")
pkg=$(grep -m1 '^package:' <<<"$badging")
echo "$pkg"
[[ "$pkg" == *" name='org.dash.wallet.mobile' "* ]] || fail "package is not org.dash.wallet.mobile"
[[ "$pkg" == *" versionCode='$code' "* ]] || fail "versionCode is not $code"
[[ "$pkg" == *" versionName='$version' "* ]] || fail "versionName is not $version"
grep -qx "minSdkVersion:'29'" <<<"$badging" || fail "minSdkVersion is not 29"
native=$(grep '^native-code:' <<<"$badging" || true)
[[ "$native" == "native-code: 'arm64-v8a'" ]] || fail "native code is '${native#native-code: }', not arm64-v8a alone"
grep -E "^(minSdkVersion|targetSdkVersion|native-code):" <<<"$badging"
# Whole reads, not `| grep -q`: grep stopping early kills the writer, and pipefail would call that a failure.
lib=$(mktemp)
trap 'rm -f "$lib"' EXIT
unzip -p "$apk" lib/arm64-v8a/libdw_app.so >"$lib"
grep -aqF "$version" "$lib" || fail "libdw_app.so does not carry version $version"
python3 -I - "$apk" <<'PY'
import os, struct, sys, zipfile

PAGE = 16384
PT_LOAD = 1
apk = sys.argv[1]

def fail(msg):
    print(f"::error::android-apk-check: {os.path.basename(apk)}: {msg}", file=sys.stderr)
    sys.exit(1)

def read_range(z, info, start, length):
    with z.open(info) as fp:
        pos = 0
        while pos < start:
            chunk = fp.read(min(65536, start - pos))
            if not chunk:
                return b""
            pos += len(chunk)
        out = bytearray()
        while len(out) < length:
            chunk = fp.read(min(65536, length - len(out)))
            if not chunk:
                break
            out.extend(chunk)
        return bytes(out)

with zipfile.ZipFile(apk) as z:
    libs = [
        i for i in z.infolist()
        if i.filename.startswith(("lib/arm64-v8a/", "lib/x86_64/")) and i.filename.endswith(".so")
    ]
    if not libs:
        fail("has no 64-bit native libraries")
    for info in libs:
        hdr = read_range(z, info, 0, 64)
        if len(hdr) < 64 or hdr[:4] != b"\x7fELF" or hdr[4] != 2 or hdr[5] != 1:
            fail(f"{info.filename} is not a 64-bit little-endian ELF")
        (e_phoff,) = struct.unpack_from("<Q", hdr, 32)
        e_phentsize, e_phnum = struct.unpack_from("<HH", hdr, 54)
        if e_phoff < 64 or e_phentsize < 56 or e_phnum == 0 or e_phnum == 0xFFFF:
            fail(f"{info.filename} has invalid program headers (phoff={e_phoff}, entsize={e_phentsize}, phnum={e_phnum})")
        ph_size = e_phnum * e_phentsize
        if e_phoff + ph_size > info.file_size:
            fail(f"{info.filename} program headers exceed file size")
        phdrs = read_range(z, info, e_phoff, ph_size)
        if len(phdrs) != ph_size:
            fail(f"{info.filename} program headers truncated")
        loads = 0
        for idx in range(e_phnum):
            p_type, _flags, p_offset, p_vaddr, _paddr, _filesz, _memsz, p_align = struct.unpack_from(
                "<IIQQQQQQ", phdrs, idx * e_phentsize
            )
            if p_type != PT_LOAD:
                continue
            loads += 1
            if p_align < PAGE or (p_align & (p_align - 1)) != 0:
                fail(
                    f"{info.filename} PT_LOAD #{loads} alignment is 0x{p_align:x}, "
                    f"expected a power-of-two multiple of 0x{PAGE:x}"
                )
            if (p_offset % PAGE) != (p_vaddr % PAGE):
                fail(
                    f"{info.filename} PT_LOAD #{loads} offset 0x{p_offset:x} and vaddr 0x{p_vaddr:x} "
                    f"are not congruent mod 0x{PAGE:x}"
                )
        if loads == 0:
            fail(f"{info.filename} has no PT_LOAD segments")
print(f"android-apk-check: {len(libs)} 64-bit native library(s) 16 KB ELF-aligned")
PY

case "$want" in
unsigned)
  if [[ $(unzip -Z1 "$apk" | grep -cE '^META-INF/[^/]+\.(RSA|DSA|EC|SF)$' || true) -ne 0 ]]; then fail "has a JAR signature"; fi
  if "$ANDROID_BUILD_TOOLS/apksigner" verify "$apk" >/dev/null 2>&1; then fail "is signed"; fi
  echo "android-apk-check: unsigned, as built"
  ;;
signed)
  # Verified as for Android 7: from Android 9 (API 28) up, apksigner stops at a good v3 signature and reports v2 as false.
  verified=$("$ANDROID_BUILD_TOOLS/apksigner" verify --min-sdk-version 24 --verbose --print-certs "$apk") ||
    fail "apksigner does not verify it"
  grep -vE '^WARNING:.*(META-INF|not protected by signature)' <<<"$verified" || true
  grep -qx 'Verified using v2 scheme (APK Signature Scheme v2): true' <<<"$verified" ||
    fail "not signed with APK Signature Scheme v2"
  ;;
*) echo "usage: $0 APK VERSION unsigned|signed" >&2; exit 2 ;;
esac
echo "android-apk-check: $(basename "$apk") ($(wc -c <"$apk") bytes) passed"
