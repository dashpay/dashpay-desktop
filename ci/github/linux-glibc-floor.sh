#!/usr/bin/env bash
# GitHub Actions (release.yml): fail when the Linux release binaries need a newer glibc than MAX.
# The AppImage and .deb are built on ubuntu-22.04 (glibc 2.35) so they start on Ubuntu 22.04 and
# Debian 12 (2.36) as well as newer systems (#2155). A runner-label change, or a bundled library
# taken from somewhere newer, would raise the floor without failing anything else.
#
#   ci/github/linux-glibc-floor.sh MAX FILE...
#
# Each FILE is an ELF file, an AppImage or a directory; every ELF file an AppImage bundles or a
# directory holds is checked. Prints how many ELF files each AppImage or directory holds and the
# highest GLIBC_ symbol version needed overall. A FILE given
# here that needs no GLIBC_ version at all fails: objdump could not read it, so nothing was checked.
# A bundled ELF file objdump cannot read fails too (#2160); a bundled one that needs no GLIBC_
# version, or has no dynamic section at all (statically linked), loads no glibc and is skipped.
set -euo pipefail

max=${1:?usage: linux-glibc-floor.sh MAX FILE...}
shift
[[ $# -gt 0 ]] || { echo "usage: linux-glibc-floor.sh MAX FILE..." >&2; exit 2; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

is_elf() { [[ -f "$1" && ! -L "$1" && "$(head -c 4 "$1" | od -An -c | tr -d ' ')" == '177ELF' ]]; }

# Statically linked: readelf reads the program headers without a diagnostic, and they hold a
# LOAD segment but no INTERP or DYNAMIC one. A truncated file fails here (readelf complains).
is_static() {
  readelf -lW "$1" > "$work/phdrs" 2> "$work/phdrs.err" && [[ ! -s "$work/phdrs.err" ]] &&
    grep -q '^ *LOAD ' "$work/phdrs" && ! grep -qE '^ *(INTERP|DYNAMIC) ' "$work/phdrs"
}

worst=0 status=0
check() {
  local file=$1 label=$2 need
  if ! objdump -T "$file" > "$work/dump" 2> "$work/dump.err"; then
    if [[ "$label" != "$file" ]] && is_static "$file"; then
      return 0
    fi
    echo "::error::$label: objdump -T failed: $(head -n 1 "$work/dump.err")" >&2
    status=1
    return 0
  fi
  need=$(grep -o 'GLIBC_[0-9][0-9.]*' "$work/dump" | sed 's/^GLIBC_//' | sort -uV | tail -n 1 || true)
  if [[ -z "$need" ]]; then
    [[ "$label" == "$file" ]] || return 0
    echo "::error::$file: no GLIBC_ symbol version read (objdump -T found none)" >&2
    status=1
    return 0
  fi
  if [[ "$(printf '%s\n%s\n' "$need" "$worst" | sort -V | tail -n 1)" == "$need" ]]; then worst=$need; fi
  if [[ "$(printf '%s\n%s\n' "$need" "$max" | sort -V | tail -n 1)" != "$max" ]]; then
    echo "::error::$label needs GLIBC_$need, newer than $max" >&2
    status=1
  fi
}

# Every ELF file under ROOT, labelled NAME:path; at least one must be there.
check_tree() {
  local root=$1 name=$2 count=0 elf
  while IFS= read -r -d '' elf; do
    is_elf "$elf" || continue
    check "$elf" "$name:${elf#"$root"/}"
    count=$((count + 1))
  done < <(find "$root" -type f -print0)
  [[ $count -gt 0 ]] || { echo "::error::$name holds no ELF files" >&2; exit 1; }
  echo "$name: $count ELF files checked"
}

for file in "$@"; do
  if [[ -d "$file" ]]; then
    check_tree "${file%/}" "$file"
    continue
  fi
  is_elf "$file" || { echo "::error::$file is not an ELF file" >&2; exit 1; }
  if [[ "$file" == *.AppImage ]]; then
    dir="$work/$(basename "$file")"
    mkdir -p "$dir"
    abs=$(cd "$(dirname "$file")" && pwd)/$(basename "$file")
    (cd "$dir" && "$abs" --appimage-extract > /dev/null)
    check_tree "$dir/squashfs-root" "$(basename "$file")"
  else
    check "$file" "$file"
  fi
done
[[ "$worst" != 0 ]] || { echo "::error::no GLIBC_ symbol version read from any file" >&2; exit 1; }
echo "highest glibc symbol version needed: GLIBC_$worst (limit $max)"
exit "$status"
