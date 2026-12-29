#!/usr/bin/env bash
# Tests ci/github/linux-glibc-floor.sh against a binary of the runner itself (bash).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
script=$here/linux-glibc-floor.sh
bin=$(command -v bash)
fail() { echo "linux-glibc-floor-test: $*" >&2; exit 1; }

out=$("$script" 99.0 "$bin" 2>&1) || fail "a limit above every version failed: $out"
need=$(sed -n 's/^highest glibc symbol version needed: GLIBC_\([0-9.]*\) .*/\1/p' <<< "$out")
[[ -n "$need" ]] || fail "no highest version printed: $out"
"$script" "$need" "$bin" > /dev/null 2>&1 || fail "a limit equal to the highest version ($need) failed"
if out=$("$script" 2.0 "$bin" 2>&1); then fail "a limit below the highest version passed: $out"; fi
grep -q "needs GLIBC_$need, newer than 2.0" <<< "$out" || fail "no error names the version: $out"
if "$script" 99.0 "$script" > /dev/null 2>&1; then fail "a non-ELF file passed"; fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '\177ELFjunk' > "$work/junk"
if "$script" 99.0 "$work/junk" > /dev/null 2>&1; then fail "an ELF file objdump cannot read passed"; fi
if "$script" 99.0 "$bin" "$work/junk" > /dev/null 2>&1; then fail "an unreadable ELF file beside a good one passed"; fi
if "$script" 99.0 > /dev/null 2>&1; then fail "no file passed"; fi

# A stand-in AppImage: an ELF file whose --appimage-extract runs $DW_FAKE_EXTRACT in its directory.
cat > "$work/fake.c" <<'EOF'
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
  if (argc > 1 && strcmp(argv[1], "--appimage-extract") == 0) return system(getenv("DW_FAKE_EXTRACT")) == 0 ? 0 : 1;
  return 1;
}
EOF
cc -o "$work/fake.AppImage" "$work/fake.c" || fail "cc could not build the stand-in AppImage"
cat > "$work/start.s" <<'EOF'
.globl _start
_start:
  mov $60, %eax
  xor %edi, %edi
  syscall
EOF
as -o "$work/start.o" "$work/start.s" || fail "as could not build the static stand-in"
ld -o "$work/static" "$work/start.o" || fail "ld could not link the static stand-in"
export DW_BIN=$bin DW_JUNK=$work/junk DW_STATIC=$work/static
# shellcheck disable=SC2016 # expanded by the stand-in's shell
good='mkdir -p squashfs-root/usr/lib && cp "$DW_BIN" squashfs-root/usr/lib/good'
out=$(DW_FAKE_EXTRACT=$good "$script" 99.0 "$work/fake.AppImage" 2>&1) || fail "a readable bundled file failed: $out"
grep -q '^fake.AppImage: 1 ELF files checked$' <<< "$out" || fail "the bundled file was not checked: $out"
# A bundled ELF file objdump cannot read fails, by name, beside a readable one (#2160).
if out=$(DW_FAKE_EXTRACT="$good && cp \"\$DW_JUNK\" squashfs-root/usr/lib/junk.so" "$script" 99.0 "$work/fake.AppImage" 2>&1); then
  fail "a bundled ELF file objdump cannot read passed: $out"
fi
grep -q 'fake.AppImage:usr/lib/junk.so: objdump -T failed' <<< "$out" || fail "the error does not name the unreadable bundled file: $out"
# A statically linked bundled file loads no glibc from the system: skipped. Named on the command line, it fails.
out=$(DW_FAKE_EXTRACT="$good && cp \"\$DW_STATIC\" squashfs-root/usr/lib/static" "$script" 99.0 "$work/fake.AppImage" 2>&1) ||
  fail "a statically linked bundled file failed: $out"
if "$script" 99.0 "$work/static" > /dev/null 2>&1; then fail "a statically linked FILE named on the command line passed"; fi
# A truncated ELF file, whose header still reads, is not taken for a static one.
head -c 64 "$bin" > "$work/trunc64"
head -c 5000 "$bin" > "$work/trunc5k"
export DW_TRUNC64=$work/trunc64 DW_TRUNC5K=$work/trunc5k
for t in DW_TRUNC64 DW_TRUNC5K; do
  if out=$(DW_FAKE_EXTRACT="$good && cp \"\$$t\" squashfs-root/usr/lib/truncated" "$script" 99.0 "$work/fake.AppImage" 2>&1); then
    fail "a truncated bundled ELF file ($t) passed: $out"
  fi
  grep -q 'fake.AppImage:usr/lib/truncated: objdump -T failed' <<< "$out" || fail "the error does not name the truncated file: $out"
done
# A directory is checked as an AppImage's tree is.
mkdir -p "$work/tree/lib"
cp "$bin" "$work/tree/lib/good"
out=$("$script" 99.0 "$work/tree" 2>&1) || fail "a directory of readable files failed: $out"
grep -q "^$work/tree: 1 ELF files checked$" <<< "$out" || fail "the directory's file was not checked: $out"
cp "$work/junk" "$work/tree/lib/junk.so"
if out=$("$script" 99.0 "$work/tree" 2>&1); then fail "a directory holding an unreadable ELF file passed: $out"; fi
grep -q "$work/tree:lib/junk.so: objdump -T failed" <<< "$out" || fail "the error does not name the directory's unreadable file: $out"
echo "linux-glibc-floor-test: ok (bash needs GLIBC_$need)"
