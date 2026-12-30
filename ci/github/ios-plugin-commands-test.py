#!/usr/bin/env python3
"""Check that ios-plugin-commands.py names a command the built app lacks, and reads the plugin's own sources."""

from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PLUGIN = HERE.parent.parent / "rust/crates/tauri-plugin-dw-device/ios/Sources"
SWIFT = """
@objc public func plain(_ invoke: Invoke) {
@objc public func thrower(_ invoke: Invoke) throws {
@objc public func later(_ invoke: Invoke) async throws {
@objc func tapped(_ sender: UIControl) {
"""


def check(selectors, sources=None):
    with tempfile.TemporaryDirectory() as temp:
        app = Path(temp, "app")
        app.write_bytes(b"\0" + b"".join(s.encode() + b"\0" for s in selectors))
        if sources is None:
            sources = Path(temp, "Sources")
            sources.mkdir()
            (sources / "Plugin.swift").write_text(SWIFT)
        return subprocess.run(
            [sys.executable, "-I", HERE / "ios-plugin-commands.py", app, sources], capture_output=True, text=True, check=False
        )


ALL = ["plain:", "thrower:error:", "later:completionHandler:"]
assert check(ALL).returncode == 0
for gone in ALL:
    result = check([s for s in ALL if s != gone] + [f"x{gone}", gone.split(":")[0]])
    assert result.returncode == 1 and f"lacks {gone} (Plugin.swift)" in result.stderr, result.stderr
real = check([], PLUGIN)
assert real.returncode == 1 and "copySecret:error:" in real.stderr and "get:error:" in real.stderr, real.stderr
print("ios-plugin-commands-test: ok")
