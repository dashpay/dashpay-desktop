#!/usr/bin/env python3
"""Fails when a macOS program names a library that it cannot find at launch (#3146).

  python3 -I ci/github/macos-rpath-check.py PROGRAM...

An @rpath library is looked for in the program's own LC_RPATH folders. The app brings no library, so the only one it may name
that way is Apple's Swift with /usr/lib/swift among those folders. Built for a macOS before 10.14.4, the Intel half named
@rpath/libswiftCore.dylib without any folder, and ended before its first line; the Apple silicon half of the same app ran.
Reads every architecture of the file, on any system, so the arm64 builder checks the Intel half too.
"""

import pathlib
import struct
import sys

ARCHS = {0x01000007: "x86_64", 0x0100000C: "arm64"}
FAT, THIN = 0xCAFEBABE, 0xFEEDFACF
LOAD, WEAK, REEXPORT, UPWARD, RPATH = 0xC, 0x18, 0x1F, 0x23, 0x1C
SWIFT = "/usr/lib/swift"


def halves(data: bytes):
    if len(data) >= 8 and struct.unpack(">I", data[:4])[0] == FAT:
        for i in range(struct.unpack(">I", data[4:8])[0]):
            cpu, _, start, size, _ = struct.unpack(">5I", data[8 + 20 * i:28 + 20 * i])
            yield cpu, data[start:start + size]
    elif len(data) >= 32 and struct.unpack("<I", data[:4])[0] == THIN:
        yield struct.unpack("<I", data[4:8])[0], data
    else:
        raise ValueError("not a 64-bit Mach-O file")


def names(half: bytes):
    """The libraries it names and its LC_RPATH folders."""
    if struct.unpack("<I", half[:4])[0] != THIN:
        raise ValueError("not a 64-bit Mach-O file")
    libraries, folders, at = [], [], 32
    for _ in range(struct.unpack("<I", half[16:20])[0]):
        command, size = struct.unpack("<II", half[at:at + 8])
        if size < 8 or at + size > len(half):
            raise ValueError("cut off")
        kind = command & 0x7FFFFFFF
        if kind in (LOAD, WEAK, REEXPORT, UPWARD, RPATH):
            name = half[at + struct.unpack("<I", half[at + 8:at + 12])[0]:at + size].split(b"\0")[0].decode()
            (folders if kind == RPATH else libraries).append(name)
        at += size
    return libraries, folders


def check(path: str) -> list[str]:
    breaks = []
    for cpu, half in halves(pathlib.Path(path).read_bytes()):
        arch = ARCHS.get(cpu, hex(cpu))
        libraries, folders = names(half)
        if not libraries:
            raise ValueError(f"{arch}: names no library")
        lost = [lib for lib in libraries if lib.startswith("@rpath/")
                and not (lib.startswith("@rpath/libswift") and SWIFT in folders)]
        print(f"{path}: {arch}: {len(libraries)} libraries, {len(lost)} that it cannot find")
        breaks += [f"{path}: {arch}: {lib} is in none of its folders ({', '.join(folders) or 'it has none'})" for lib in lost]
    return breaks


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    breaks = []
    for path in sys.argv[1:]:
        try:
            breaks += check(path)
        except (OSError, ValueError, struct.error) as error:
            breaks.append(f"{path}: {error}")
    for line in breaks:
        print(f"::error::macos-rpath-check: {line}")
    return 1 if breaks else 0


if __name__ == "__main__":
    sys.exit(main())
