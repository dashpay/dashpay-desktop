#!/usr/bin/env python3
"""ios-release-build.sh: does the built iOS app hold every native command of the device plugin?

  ios-plugin-commands.py EXECUTABLE SOURCES_DIR

Tauri finds a plugin's command by its Objective-C selector while the app runs. The linker drops an extension in a
Swift file nothing else refers to, and the build still succeeds: each call then fails with "No command ... found".
Fails, naming them, when the selector of a command declared in SOURCES_DIR is not in EXECUTABLE.
"""

from pathlib import Path
import re
import sys

COMMAND = re.compile(r"@objc\s+(?:(?:public|open|override)\s+)*func\s+(\w+)\(_\s+\w+:\s*Invoke\)\s*(async)?\s*(throws)?")


def selectors(source):
    for name, is_async, throws in COMMAND.findall(source):
        yield f"{name}:" + ("completionHandler:" if is_async else "error:" if throws else "")


def main():
    executable, sources = map(Path, sys.argv[1:])
    wanted = {s: f.name for f in sorted(sources.glob("**/*.swift")) for s in selectors(f.read_text())}
    if not wanted:
        sys.exit(f"::error::ios-plugin-commands: no commands in {sources}")
    binary = executable.read_bytes()
    missing = [f"{s} ({f})" for s, f in wanted.items() if b"\0" + s.encode() + b"\0" not in binary]
    if missing:
        sys.exit(f"::error::ios-plugin-commands: the app lacks {', '.join(missing)}: the linker dropped its file")
    print(f"ios-plugin-commands: the app holds all {len(wanted)} commands of the device plugin")


main()
