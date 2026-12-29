#!/usr/bin/env python3
"""Check that the unsigned iOS build pins SwiftPM before the archive starts."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
REVISION = "207e4bfe5d36fdd0cc08f28d1849ff94ac7e24b8"


def run_case(packages=True, cargo_fails=False):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        scripts = root / "ci/github"
        scripts.mkdir(parents=True)
        for name in ("ios-release-build.sh", "ios-swift-seed.sh", "ios-swift-pins.py", "mobile-version.sh"):
            shutil.copy2(HERE / name, scripts / name)
        crate = root / "tauri"
        swift = crate / "mobile/ios-api/Package.swift"
        swift.parent.mkdir(parents=True)
        swift.write_text('url: "https://github.com/Brendonovich/swift-rs"\n')
        resolved = swift.with_name("Package.resolved")
        bindir = root / "bin"
        bindir.mkdir()
        archive = (
            'if [ "$1" = -version ]; then exit 0; fi\n'
            'touch "$RUNNER_TEMP/archived"\n'
            'grep -q "$PIN" "$LOCK" && exit 23\nexit 24\n'
        )
        for name, body in {
            "uname": "echo Darwin",
            "cargo": "exit 7" if cargo_fails else 'printf "%s\\n" "$METADATA"',
            "xcodebuild": archive,
        }.items():
            tool = bindir / name
            tool.write_text(f"#!/bin/sh\n{body}\n")
            tool.chmod(0o755)
        metadata = {"packages": [{"name": "tauri", "manifest_path": str(crate / "Cargo.toml")}] if packages else []}
        result = subprocess.run(
            ["bash", str(scripts / "ios-release-build.sh"), str(root / "out"), "1.0.0-rc.1"],
            env={
                **os.environ,
                "PATH": f"{bindir}:{os.environ['PATH']}",
                "RUNNER_TEMP": temp,
                "PROTOC": "unused",
                "NODE_BINARY": "unused",
                "METADATA": json.dumps(metadata),
                "LOCK": str(resolved),
                "PIN": REVISION,
            },
            capture_output=True,
            text=True,
            check=False,
        )
        assert not resolved.exists(), "the build must clean up its temporary pin"
        return result, (root / "archived").exists()


result, archived = run_case()
assert result.returncode == 23 and archived, result.stderr
print("ok   archive sees the pinned revision")
result, archived = run_case(cargo_fails=True)
assert result.returncode == 7 and not archived, result.stderr
print("ok   cargo metadata failure stops the archive")
result, archived = run_case(packages=False)
assert result.returncode != 0 and not archived and "found no Swift Package.swift" in result.stderr, result.stderr
print("ok   missing Swift packages stop the archive")
