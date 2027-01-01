#!/usr/bin/env python3
"""Tests ci/github/macos-rpath-check.py on small Mach-O files made here."""

import json
import pathlib
import re
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
INTEL, ARM = 0x01000007, 0x0100000C
LOAD, WEAK, RPATH, MIN_VERSION = 0xC, 0x80000018, 0x8000001C, 0x24
SYSTEM = (LOAD, "/usr/lib/libSystem.B.dylib")
CORE = (LOAD, "@rpath/libswiftCore.dylib")


def half(cpu, *commands):
    body = struct.pack("<4I", MIN_VERSION, 16, 0x000A0D00, 0)
    for kind, name in commands:
        start = 12 if kind == RPATH else 24
        raw = name.encode() + b"\0"
        size = (start + len(raw) + 7) // 8 * 8
        body += (struct.pack("<3I", kind, size, start).ljust(start, b"\0") + raw).ljust(size, b"\0")
    return struct.pack("<8I", 0xFEEDFACF, cpu, 3, 2, len(commands) + 1, len(body), 0, 0) + body


def universal(*halves):
    at, table, data = 4096, b"", b""
    for part in halves:
        table += struct.pack(">5I", struct.unpack("<I", part[4:8])[0], 3, at + len(data), len(part), 12)
        data += part
    return (struct.pack(">2I", 0xCAFEBABE, len(halves)) + table).ljust(at, b"\0") + data


class Check(unittest.TestCase):
    def run_check(self, *files):
        with tempfile.TemporaryDirectory() as temp:
            paths = []
            for i, data in enumerate(files):
                paths.append(pathlib.Path(temp) / f"app{i}")
                paths[-1].write_bytes(data)
            done = subprocess.run([sys.executable, "-I", str(ROOT / "ci/github/macos-rpath-check.py"), *map(str, paths)],
                                  capture_output=True, text=True, timeout=60)
            return done.returncode, done.stdout + done.stderr

    def test_what_starts(self):
        for name, data in {
            "system libraries": half(ARM, SYSTEM, (LOAD, "/usr/lib/swift/libswiftCore.dylib")),
            "Swift with its folder": half(INTEL, SYSTEM, CORE, (RPATH, "/usr/lib/swift")),
            "an optional Swift library that older systems lack": half(ARM, SYSTEM, (WEAK, "/usr/lib/swift/libswiftSpatial.dylib")),
            "a framework of the system": half(ARM, SYSTEM, (LOAD, "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit")),
            "both halves": universal(half(INTEL, SYSTEM), half(ARM, SYSTEM)),
        }.items():
            with self.subTest(name):
                self.assertEqual(self.run_check(data)[0], 0)

    def test_what_does_not(self):
        for name, data in {
            "Swift without a folder": half(INTEL, SYSTEM, CORE),
            "an optional Swift library without a folder": half(INTEL, SYSTEM, (WEAK, "@rpath/libswiftDarwin.dylib")),
            "Swift with another folder": half(INTEL, SYSTEM, CORE, (RPATH, "@executable_path/../Frameworks")),
            "another library beside Swift's folder": half(ARM, SYSTEM, (LOAD, "@rpath/libother.dylib"), (RPATH, "/usr/lib/swift")),
            "a library of Homebrew's": half(ARM, SYSTEM, (LOAD, "/opt/homebrew/opt/openssl@3/lib/libssl.3.dylib")),
            "an optional library of Homebrew's": half(INTEL, SYSTEM, (WEAK, "/usr/local/lib/libhidapi.0.dylib")),
            "a library beside the program": half(ARM, SYSTEM, (LOAD, "@executable_path/../Frameworks/libother.dylib")),
            "a way out of the system's folders": half(ARM, SYSTEM, (LOAD, "/usr/lib/../local/lib/libother.dylib")),
            "a Swift library that older systems lack": half(ARM, SYSTEM, (LOAD, "/usr/lib/swift/libswift_Concurrency.dylib")),
            "the same through its folder": half(INTEL, SYSTEM, (LOAD, "@rpath/libswift_Concurrency.dylib"), (RPATH, "/usr/lib/swift")),
        }.items():
            with self.subTest(name):
                self.assertEqual(self.run_check(data)[0], 1)

    def test_each_half_counts(self):
        for halves, broken in (((half(INTEL, SYSTEM, CORE), half(ARM, SYSTEM)), "x86_64"), ((half(INTEL, SYSTEM), half(ARM, SYSTEM, CORE)), "arm64")):
            code, said = self.run_check(universal(*halves))
            self.assertEqual(code, 1)
            self.assertIn(f"{broken}: @rpath/libswiftCore.dylib is in none of its folders (it has none)", said)
        self.assertEqual(self.run_check(half(ARM, SYSTEM), half(INTEL, SYSTEM, CORE))[0], 1)

    def test_no_answer_is_a_failure(self):
        for name, data in {"empty": b"", "a script": b"#!/bin/sh\n" * 9, "no library": half(ARM), "no half": universal(), "cut off": half(INTEL, SYSTEM)[:60],
                           "32-bit half": universal(half(ARM, SYSTEM), struct.pack("<8I", 0xFEEDFACE, 7, 3, 2, 0, 0, 0, 0))}.items():
            with self.subTest(name):
                self.assertEqual(self.run_check(data)[0], 1)
        self.assertEqual(self.run_check()[0], 2)

    def test_the_app_is_built_for_a_system_that_has_swift(self):
        # Three places say which macOS is the oldest: the bundle, Cargo's C code and linker, and dw-desktop's Swift.
        floor = json.loads((ROOT / "rust/crates/dw-app/tauri.conf.json").read_text())["bundle"]["macOS"]["minimumSystemVersion"]
        self.assertGreaterEqual(tuple(map(int, floor.split("."))), (11, 0))
        cargo = (ROOT / "rust/.cargo/config.toml").read_text()
        self.assertEqual(re.findall(r'^MACOSX_DEPLOYMENT_TARGET = \{ value = "([^"]*)"', cargo, re.M), [floor])
        swift = (ROOT / "rust/crates/dw-desktop/build.rs").read_text()
        self.assertEqual(re.findall(r"-apple-macosx([\d.]+)", swift), [floor])
        paths = (ROOT / ".github/workflows/release.yml").read_text().split("\n  pull_request:\n")[1].split("\n  schedule:\n")[0]
        for path in ("rust/crates/dw-app/tauri.conf.json", "rust/.cargo/config.toml", "rust/crates/dw-desktop/build.rs", ".github/workflows/macos-qa.yml"):
            self.assertIn(f"      - {path}\n", paths + "\n")

    def test_an_intel_run_counts_for_no_release(self):
        workflow = (ROOT / ".github/workflows/macos-qa.yml").read_text()
        name = next(line for line in workflow.splitlines() if line.startswith("run-name:"))
        self.assertEqual(name.count("format('macOS "), name.count("inputs.mac == 'intel' && ' on Intel'"))
        for title in ("app test{0} of", "update test before release{0} from", "update test{0} from", "release QA{0} of"):
            self.assertIn(f"format('macOS {title}", name)
        self.assertIn("runs-on: ${{ inputs.mac == 'intel' && 'macos-15-intel' || 'macos-latest' }}", workflow)

    def test_the_release_uses_it(self):
        workflow = (ROOT / ".github/workflows/release.yml").read_text()
        build = workflow.split("\n  macos-build:\n")[1].split("\n  macos:\n")[0]
        self.assertIn('python3 -I ci/github/macos-rpath-check.py "$bin"', build)
        self.assertIn("ci/github/macos-rpath-check-test.py", workflow)

    def test_the_release_opens_each_half_on_its_own_mac(self):
        jobs = (ROOT / ".github/workflows/release.yml").read_text()
        build = jobs.split("\n  macos-build:\n")[1].split("\n  macos:\n")[0]
        self.assertIn("    runs-on: macos-26\n", build)
        self.assertIn("if: ${{ matrix.arch == 'arm64' }}", build)
        self.assertIn("macos-launch-screenshot.sh launch-macos-arm64", build)
        bundle = jobs.split("\n  macos:\n")[1].split("\n  macos-sign:\n")[0]
        self.assertIn("    runs-on: macos-15-intel\n", bundle)
        self.assertIn('python3 -I ci/github/macos-rpath-check.py "$app/Contents/MacOS/dashpay-desktop"', bundle)
        self.assertIn('macos-launch-screenshot.sh launch-macos "$RUNNER_TEMP/launch" 30 "$APP"', bundle)

    def test_a_stable_tags_app_is_packed_where_it_is_packed_again(self):
        jobs = (ROOT / ".github/workflows/release.yml").read_text()
        sign = jobs.split("\n  macos-sign:\n")[1].split("\n  dashpay-desktop-rc-feed:\n")[0]
        self.assertIn("    runs-on: ${{ needs.decide.outputs.detached == 'true' && 'macos-15' || 'macos-15-intel' }}\n", sign)
        self.assertIn("    runs-on: macos-15\n", (ROOT / ".github/workflows/release-publish-signed.yml").read_text())


if __name__ == "__main__":
    unittest.main()
