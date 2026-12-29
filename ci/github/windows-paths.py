#!/usr/bin/env python3
"""Fails if a tracked path cannot be checked out on Windows.

Git for Windows refuses the whole checkout ("error: invalid path") when one path
component is a reserved device name (CON, PRN, AUX, NUL, COM1-9, LPT1-9, CONIN$,
CONOUT$, with or without an extension), ends in a dot or a space, or contains
<>:"|?*\\ or a control character. A fuzz seed named `nul` (b6b3da4b) broke every
Windows job that way; the Linux lint job runs this so the next one fails there.

It also fails on files or directories that differ only in case, and on two modules whose
import specifiers differ only in case (`PoolIcon.tsx` beside `poolIcon.ts`): on
the case-insensitive disks of Windows and macOS an import of one resolves to the
other, which broke the macOS and Windows builds while Linux stayed green.

    ci/github/windows-paths.py            # checks `git ls-files` of the work tree
"""

import re
import subprocess
import sys

RESERVED = re.compile(r"(con|prn|aux|nul|com[1-9]|lpt[1-9]|conin\$|conout\$)", re.IGNORECASE)
INVALID_CHARS = set('<>:"|?*\\') | {chr(c) for c in range(32)}
MODULE_SUFFIXES = (".d.ts", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs")


def problem(component: str) -> str | None:
    if component.endswith((".", " ")):
        return "ends in a dot or a space"
    bad = sorted(INVALID_CHARS.intersection(component))
    if bad:
        return f"contains {', '.join(repr(c) for c in bad)}"
    if RESERVED.fullmatch(component.split(".", 1)[0].rstrip(" ")):
        return "is a reserved device name"
    return None


def module_stem(path: str) -> str | None:
    for suffix in MODULE_SUFFIXES:
        if path.endswith(suffix):
            return path[: -len(suffix)]
    return None


def case_collisions(paths: list[str]) -> list[str]:
    by_path: dict[str, set[str]] = {}
    by_module: dict[str, set[str]] = {}
    directories = set()
    for path in paths:
        parent = path.rpartition("/")[0]
        while parent and parent not in directories:
            directories.add(parent)
            by_path.setdefault(parent.lower(), set()).add(parent)
            parent = parent.rpartition("/")[0]
        by_path.setdefault(path.lower(), set()).add(path)
        stem = module_stem(path)
        if stem is not None:
            by_module.setdefault(stem.lower(), set()).add(stem)
    for directory in directories:
        if directory.lower() in by_module:
            by_module[directory.lower()].add(directory)
    failures = [f"{sorted(group)!r} differ only in case" for group in by_path.values() if len(group) > 1]
    failures += [
        f"modules {sorted(group)!r} differ only in case" for group in by_module.values() if len(group) > 1
    ]
    return failures


def main() -> int:
    listed = subprocess.run(["git", "ls-files", "-z"], check=True, capture_output=True).stdout
    paths = [p for p in listed.decode("utf-8", "surrogateescape").split("\0") if p]
    failures = []
    for path in paths:
        for component in path.split("/"):
            reason = problem(component)
            if reason:
                failures.append(f"{path!r}: {component!r} {reason}")
                break
    collisions = case_collisions(paths)
    for failure in failures:
        print(f"Windows-invalid path: {failure}", file=sys.stderr)
    for collision in collisions:
        print(f"Case collision: {collision}", file=sys.stderr)
    if failures or collisions:
        return 1
    print(f"{len(paths)} tracked paths are valid on Windows")
    return 0


if __name__ == "__main__":
    sys.exit(main())
