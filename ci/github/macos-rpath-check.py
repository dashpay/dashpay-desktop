#!/usr/bin/env python3
"""Fails when a macOS program names a library that a user's Mac may not have (#3146).

  python3 -I ci/github/macos-rpath-check.py PROGRAM...

The app brings no library, so it may name only the system's, under /usr/lib and /System/Library. An @rpath library is looked for
in the program's own LC_RPATH folders: the only one allowed is Apple's Swift with /usr/lib/swift among those folders. Built for a
macOS before 10.14.4, the Intel half named @rpath/libswiftCore.dylib without any folder, and ended before its first line; the
Apple silicon half of the same app ran. A Swift library that the app can't start without must be one of MACOS_HAS, because newer
systems bring more of them than the oldest one the app supports. It may name any other of the system's as optional (LC_LOAD_WEAK_DYLIB):
macOS starts the app without it.
It reads names only, of every architecture of the file, on any system. It can't tell whether the oldest macOS has a framework or
library of the system's other than Swift's, or everything that the app calls in it.
"""

import pathlib
import struct
import sys

ARCHS = {0x01000007: "x86_64", 0x0100000C: "arm64"}
FAT, THIN = 0xCAFEBABE, 0xFEEDFACF
LOAD, WEAK, REEXPORT, UPWARD, RPATH = 0xC, 0x18, 0x1F, 0x23, 0x1C
SWIFT = "/usr/lib/swift"
SYSTEM = ("/usr/lib/", "/System/Library/")
# Every macOS that the app supports has them. Before adding one, look up the first macOS that has it.
MACOS_HAS = ("libswiftCore.dylib", "libswiftFoundation.dylib")


def halves(data: bytes):
    if len(data) >= 8 and struct.unpack(">I", data[:4])[0] == FAT:
        count = struct.unpack(">I", data[4:8])[0]
        if not count:
            raise ValueError("a universal file without any half")
        for i in range(count):
            cpu, _, start, size, _ = struct.unpack(">5I", data[8 + 20 * i:28 + 20 * i])
            yield cpu, data[start:start + size]
    elif len(data) >= 32 and struct.unpack("<I", data[:4])[0] == THIN:
        yield struct.unpack("<I", data[4:8])[0], data
    else:
        raise ValueError("not a 64-bit Mach-O file")


def names(half: bytes):
    """The libraries it names, each with whether it is optional, and its LC_RPATH folders."""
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
            if kind == RPATH:
                folders.append(name)
            else:
                libraries.append((name, kind == WEAK))
        at += size
    return libraries, folders


def why_not(library: str, optional: bool, folders: list[str]) -> str:
    """Why a user's Mac may not have it, or nothing."""
    folder, _, name = library.rpartition("/")
    if folder == "@rpath":
        if not name.startswith("libswift") or SWIFT not in folders:
            return f"is in none of its folders ({', '.join(folders) or 'it has none'})"
    elif ".." in library.split("/") or not library.startswith(SYSTEM):
        return "is not one of the system's, and the app brings none"
    if folder in ("@rpath", SWIFT) and not optional and name not in MACOS_HAS:
        return "is not on the list of the Swift libraries that every supported macOS has (MACOS_HAS)"
    return ""


def check(path: str) -> list[str]:
    breaks = []
    for cpu, half in halves(pathlib.Path(path).read_bytes()):
        arch = ARCHS.get(cpu, hex(cpu))
        libraries, folders = names(half)
        if not libraries:
            raise ValueError(f"{arch}: names no library")
        lost = [f"{lib} {why}" for lib, optional in libraries if (why := why_not(lib, optional, folders))]
        print(f"{path}: {arch}: {len(libraries)} libraries, {len(lost)} that a user's Mac may not have")
        breaks += [f"{path}: {arch}: {line}" for line in lost]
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
