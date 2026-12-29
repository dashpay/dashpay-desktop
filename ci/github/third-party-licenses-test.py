#!/usr/bin/env python3
"""Tests ci/github/third-party-licenses.py against stand-in bundles, and apps/desktop/scripts/licenses.mjs --check
against changed lockfiles and pins (needs dpkg-deb and node)."""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[1]
LICENSES = REPO / "apps/desktop/licenses"
NAME = "THIRD-PARTY-LICENSES.txt"
NOTICE = (LICENSES / NAME).read_bytes()


class Bundles(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = pathlib.Path(tmp.name)

    def check(self, path, version="1.0.0-rc.64"):
        r = subprocess.run([sys.executable, "-I", HERE / "third-party-licenses.py", version, path], capture_output=True, text=True)
        return r.returncode, r.stderr

    def file(self, path, data=b""):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def deb(self, files):
        root = self.work / "deb"
        shutil.rmtree(root, ignore_errors=True)
        self.file(root / "DEBIAN/control", b"Package: t\nVersion: 1\nArchitecture: all\nMaintainer: t <t@example.org>\nDescription: t\n")
        for path, data in files.items():
            self.file(root / path, data)
        out = self.work / "t.deb"
        subprocess.run(["dpkg-deb", "-Zgzip", "--root-owner-group", "--build", root, out], check=True, stdout=subprocess.DEVNULL)
        return out

    def appimage(self, files):
        """A script whose --appimage-extract copies a tree, as the real one unpacks its own."""
        root = self.work / "tree"
        shutil.rmtree(root, ignore_errors=True)
        for path, data in files.items():
            self.file(root / path, data)
        return self.file(self.work / "t.AppImage", f'#!/bin/sh\n[ "$1" = --appimage-extract ] && cp -r "{root}" squashfs-root\n'.encode())

    def test_apps(self):
        for app, notice in (("mac/T.app/Contents/MacOS/t", "mac/T.app/Contents/Resources"), ("windows/t.exe", "windows")):
            exe = self.file(self.work / app)
            code, err = self.check(exe)
            self.assertEqual(code, 1)
            self.assertIn(f"ships no {NAME}", err)
            self.file(self.work / notice / NAME, NOTICE[:-1])
            code, err = self.check(exe)
            self.assertEqual(code, 1)
            self.assertIn("not this checkout's notice", err)
            self.file(self.work / notice / NAME, NOTICE)
            self.assertEqual(self.check(exe)[0], 0, app)

    def test_linux_packages(self):
        for make in (self.deb, self.appimage):
            shipped = f"usr/lib/dashpay-desktop/{NAME}"
            code, err = self.check(make({"usr/bin/dashpay-desktop": b""}))
            self.assertEqual(code, 1)
            self.assertIn(f"ships no {NAME}", err)
            self.assertEqual(self.check(make({shipped: b"old"}))[0], 1)
            self.assertEqual(self.check(make({shipped: NOTICE, "usr/lib/libgtk-3.so.0": b""}))[0], 0)
            code, err = self.check(make({shipped: NOTICE, "usr/lib/libgtk-3.so.0": b""}), "1.0.0")
            self.assertEqual(code, 0)
            self.assertNotIn("::warning::", err)

    def test_a_library_the_notice_does_not_cover(self):
        """An error, but a warning in a final version, whose commit a candidate has already fixed."""
        shipped, library = f"usr/lib/dashpay-desktop/{NAME}", "usr/lib/libunheard-of.so.9"
        says = "bundles libunheard-of.so.9, which the third-party license notice does not cover"
        for make in (self.deb, self.appimage):
            for version in ("1.0.0-rc.64", "1.0.0-dev.57.g1a2b3c4", "0.0.0-rel1"):
                code, err = self.check(make({shipped: NOTICE, library: b""}), version)
                self.assertEqual(code, 1, version)
                self.assertRegex(err, f"::error::.*{says}")
            code, err = self.check(make({shipped: NOTICE, library: b""}), "1.0.0")
            self.assertEqual(code, 0)
            self.assertRegex(err, f"::warning::.*{says}")
            self.assertNotIn("::error::", err)
            # The notice itself is an error in every version.
            for files in ({library: b""}, {shipped: b"old", library: b""}):
                code, err = self.check(make(files), "1.0.0")
                self.assertEqual(code, 1)
                self.assertIn("::error::", err)

    def test_needs_the_version(self):
        for args in ([], ["1.0.0"], [self.work], [self.work, self.work], ["v1.0.0", self.work], ["", self.work]):
            r = subprocess.run([sys.executable, "-I", HERE / "third-party-licenses.py", *args], capture_output=True, text=True)
            self.assertEqual(r.returncode, 2, args)

    def test_nothing_to_check(self):
        self.assertEqual(self.check(self.work / "missing.deb")[0], 1)


class Lockfiles(unittest.TestCase):
    FILES = [
        "apps/desktop/package.json", "apps/desktop/pnpm-lock.yaml", "apps/desktop/scripts/licenses.mjs", "rust/Cargo.lock", "rust/rust-toolchain.toml",
        "ci/github/webkitgtk.pin", "ci/github/appimage-runtime.pin", "ci/github/tauri-nsis-tools.sh", "ci/github/flatpak-bundle.sh",
    ]

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        for f in self.FILES:
            (self.root / f).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / f, self.root / f)
        shutil.copytree(LICENSES, self.root / "apps/desktop/licenses")

    def check(self):
        r = subprocess.run(["node", self.root / "apps/desktop/scripts/licenses.mjs", "--check"], capture_output=True, text=True)
        return r.returncode, r.stderr

    def edit(self, path, old, new):
        p = self.root / path
        text = p.read_text(encoding="utf-8")
        self.assertIn(old, text)
        p.write_text(text.replace(old, new, 1), encoding="utf-8")

    def stale(self, *words):
        code, err = self.check()
        self.assertEqual(code, 1, err)
        self.assertIn("the third-party notice is out of date: run `pnpm licenses`", err)
        for w in words:
            self.assertIn(w, err)

    def test_up_to_date(self):
        self.assertEqual(self.check(), (0, ""))

    def test_a_new_crate(self):
        source = "registry+https://github.com/rust-lang/crates.io-index"
        with (self.root / "rust/Cargo.lock").open("a", encoding="utf-8") as f:
            f.write(f'\n[[package]]\nname = "brand-new"\nversion = "1.2.3"\nsource = "{source}"\nchecksum = "00"\n')
        self.stale("rust/Cargo.lock: + brand-new 1.2.3")

    def test_a_git_crate_at_another_commit(self):
        lock = (self.root / "rust/Cargo.lock").read_text(encoding="utf-8")
        commit = lock.split('source = "git+', 1)[1].split('"', 1)[0].rsplit("#", 1)[1]
        self.edit("rust/Cargo.lock", commit, "0" * 40)
        self.stale("0" * 40)

    def test_a_new_npm_version(self):
        self.edit("apps/desktop/pnpm-lock.yaml", "\n  maplibre-gl@", "\n  maplibre-gl@99.")
        self.stale("pnpm-lock.yaml: + maplibre-gl@99.")

    def test_a_new_pin(self):
        self.edit("ci/github/webkitgtk.pin", "WEBKITGTK_VERSION=", "WEBKITGTK_VERSION=9")
        self.stale("the repository pins 9")

    def test_an_edited_or_missing_notice(self):
        notice = self.root / "apps/desktop/licenses" / NAME
        notice.write_bytes(NOTICE + b"\n")
        self.stale("is not the file the generator wrote")
        notice.unlink()
        self.stale("is missing")


if __name__ == "__main__":
    unittest.main()
