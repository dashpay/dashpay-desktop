#!/usr/bin/env python3
"""Unit tests for ci/github/ios-swift-pins.py (#2283)."""

from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import tempfile

SCRIPT = pathlib.Path(__file__).resolve().parent / "ios-swift-pins.py"
URL = "https://github.com/Brendonovich/swift-rs"
REV = "207e4bfe5d36fdd0cc08f28d1849ff94ac7e24b8"
VER = "1.0.9"
PINS = f"https://github.com/brendonovich/swift-rs {REV}"


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-I", str(SCRIPT), *args],
        text=True,
        capture_output=True,
    )


def make_meta(root: pathlib.Path, pkg_dirs: list[pathlib.Path]) -> pathlib.Path:
    meta = root / "meta.json"
    packages = []
    for d in pkg_dirs:
        (d / "Cargo.toml").parent.mkdir(parents=True, exist_ok=True)
        (d / "Cargo.toml").write_text("[package]\nname = 'p'\n", encoding="utf-8")
        packages.append({"manifest_path": str(d / "Cargo.toml")})
    meta.write_text(json.dumps({"packages": packages}), encoding="utf-8")
    return meta


def test_seed_identity_and_restore_preserves_existing_and_cleans_external() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        repo_pkg = tmp / "repo" / "plugin" / "ios"
        ext_pkg = tmp / "cargo-registry" / "tauri-2.13.0" / "mobile" / "ios-api"
        repo_pkg.mkdir(parents=True)
        ext_pkg.mkdir(parents=True)
        (repo_pkg / "Package.swift").write_text("// swift-tools-version:5.5\n", encoding="utf-8")
        (ext_pkg / "Package.swift").write_text("// swift-tools-version:5.3\n", encoding="utf-8")

        original = '{"version": 1, "original": true}\n'
        (repo_pkg / "Package.resolved").write_text(original, encoding="utf-8")

        meta = make_meta(tmp, [repo_pkg.parent, ext_pkg.parent.parent])
        journal = tmp / "work" / "journal.jsonl"
        backups = tmp / "work" / "backups"

        res = run(
            "seed",
            "--metadata", str(meta),
            "--journal", str(journal),
            "--backup-dir", str(backups),
            "--url", URL,
            "--rev", REV,
            "--version", VER,
        )
        assert res.returncode == 0, res.stderr
        seeded_lines = [l for l in res.stdout.splitlines() if l.strip()]
        assert len(seeded_lines) == 2, seeded_lines

        for p in (repo_pkg / "Package.resolved", ext_pkg / "Package.resolved"):
            doc = json.loads(p.read_text(encoding="utf-8"))
            assert doc["version"] == 2
            assert doc["pins"][0]["identity"] == "swift-rs", doc
            assert doc["pins"][0]["location"] == URL
            assert doc["pins"][0]["state"]["revision"] == REV

        # Restore must succeed (exit 0) even when the last seeded package is external,
        # restore pre-existing repo lockfile bytes, and delete newly created external lockfile.
        res = run("restore", "--journal", str(journal))
        assert res.returncode == 0, res.stderr
        assert (repo_pkg / "Package.resolved").read_text(encoding="utf-8") == original
        assert not (ext_pkg / "Package.resolved").exists()
    print("ok   seed writes identity=swift-rs, restore preserves existing and cleans external")


def test_verify_rejects_untouched_prewritten_seeds_alone() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        pkg = tmp / "repo" / "ios"
        pkg.mkdir(parents=True)
        (pkg / "Package.swift").write_text("// swift-tools-version:5.3\n", encoding="utf-8")
        meta = make_meta(tmp, [pkg.parent])
        journal = tmp / "work" / "journal.jsonl"
        backups = tmp / "work" / "backups"

        assert run(
            "seed",
            "--metadata", str(meta),
            "--journal", str(journal),
            "--backup-dir", str(backups),
            "--url", URL,
            "--rev", REV,
            "--version", VER,
        ).returncode == 0

        marker = tmp / "work" / "marker"
        marker.write_text("", encoding="utf-8")

        # No workspace-state.json and no modified/new Package.resolved: MUST FAIL.
        res = run(
            "verify",
            "--pins", PINS,
            "--marker", str(marker),
            "--journal", str(journal),
            "--search-root", str(tmp / "repo"),
            "--search-root", str(tmp / "work"),
        )
        assert res.returncode != 0, "untouched pre-seeded lockfiles alone must not pass verification"
        assert "untouched pre-seeded" in res.stderr, res.stderr
    print("ok   verify fails closed when only untouched prewritten seeds exist")


def test_verify_passes_with_workspace_state_and_untouched_seed() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        pkg = tmp / "repo" / "ios"
        pkg.mkdir(parents=True)
        (pkg / "Package.swift").write_text("// swift-tools-version:5.3\n", encoding="utf-8")
        meta = make_meta(tmp, [pkg.parent])
        journal = tmp / "work" / "journal.jsonl"
        backups = tmp / "work" / "backups"

        assert run(
            "seed",
            "--metadata", str(meta),
            "--journal", str(journal),
            "--backup-dir", str(backups),
            "--url", URL,
            "--rev", REV,
            "--version", VER,
        ).returncode == 0

        marker = tmp / "work" / "marker"
        marker.write_text("", encoding="utf-8")

        # Simulate SwiftPM writing workspace-state.json during xcodebuild archive while
        # leaving the already-matching Package.resolved untouched.
        build_dir = tmp / "target" / "swift-rs" / "plugin"
        build_dir.mkdir(parents=True)
        ws = build_dir / "workspace-state.json"
        ws.write_text(
            json.dumps(
                {
                    "object": {
                        "dependencies": [
                            {
                                "packageRef": {
                                    "identity": "tauri-api",
                                    "kind": "fileSystem",
                                    "location": str(tmp / "tauri-api"),
                                    "name": "Tauri",
                                },
                                "state": {"name": "fileSystem"},
                            },
                            {
                                "packageRef": {
                                    "identity": "swift-rs",
                                    "kind": "remoteSourceControl",
                                    "location": URL,
                                    "name": "SwiftRs",
                                },
                                "state": {
                                    "checkoutState": {"revision": REV, "version": VER},
                                    "name": "sourceControlCheckout",
                                },
                                "subpath": "swift-rs",
                            },
                        ]
                    },
                    "version": 6,
                }
            ),
            encoding="utf-8",
        )

        res = run(
            "verify",
            "--pins", PINS,
            "--marker", str(marker),
            "--journal", str(journal),
            "--search-root", str(tmp / "repo"),
            "--search-root", str(tmp / "target"),
        )
        assert res.returncode == 0, res.stderr
    print("ok   verify passes when workspace-state.json proves swift-rs checkout alongside untouched seed")


def test_verify_rejects_wrong_revision_in_workspace_state() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        journal = tmp / "journal.jsonl"
        journal.write_text("", encoding="utf-8")
        marker = tmp / "marker"
        marker.write_text("", encoding="utf-8")

        ws = tmp / "build" / "workspace-state.json"
        ws.parent.mkdir(parents=True)
        ws.write_text(
            json.dumps(
                {
                    "object": {
                        "dependencies": [
                            {
                                "packageRef": {
                                    "identity": "swift-rs",
                                    "kind": "remoteSourceControl",
                                    "location": URL,
                                },
                                "state": {
                                    "checkoutState": {"revision": "deadbeef", "version": "1.0.10"},
                                    "name": "sourceControlCheckout",
                                },
                            }
                        ]
                    }
                }
            ),
            encoding="utf-8",
        )

        res = run(
            "verify",
            "--pins", PINS,
            "--marker", str(marker),
            "--journal", str(journal),
            "--search-root", str(tmp / "build"),
        )
        assert res.returncode != 0
        assert "deadbeef" in res.stderr, res.stderr
    print("ok   verify rejects wrong revision in workspace-state.json")


def test_verify_accepts_build_rewritten_v1_lockfile() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        pkg = tmp / "repo" / "ios"
        pkg.mkdir(parents=True)
        (pkg / "Package.swift").write_text("// swift-tools-version:5.3\n", encoding="utf-8")
        meta = make_meta(tmp, [pkg.parent])
        journal = tmp / "work" / "journal.jsonl"
        backups = tmp / "work" / "backups"

        assert run(
            "seed",
            "--metadata", str(meta),
            "--journal", str(journal),
            "--backup-dir", str(backups),
            "--url", URL,
            "--rev", REV,
            "--version", VER,
        ).returncode == 0

        marker = tmp / "work" / "marker"
        marker.write_text("", encoding="utf-8")

        # Simulate SwiftPM rewriting Package.resolved to v1 ("package": "SwiftRs") during the build.
        (pkg / "Package.resolved").write_text(
            json.dumps(
                {
                    "object": {
                        "pins": [
                            {
                                "package": "SwiftRs",
                                "repositoryURL": URL,
                                "state": {"branch": None, "revision": REV, "version": VER},
                            }
                        ]
                    },
                    "version": 1,
                }
            ),
            encoding="utf-8",
        )

        res = run(
            "verify",
            "--pins", PINS,
            "--marker", str(marker),
            "--journal", str(journal),
            "--search-root", str(tmp / "repo"),
        )
        assert res.returncode == 0, res.stderr
    print("ok   verify accepts SwiftPM-rewritten v1 Package.resolved")


def test_verify_rejects_unexpected_remote_dependency() -> None:
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        journal = tmp / "journal.jsonl"
        journal.write_text("", encoding="utf-8")
        marker = tmp / "marker"
        marker.write_text("", encoding="utf-8")

        ws = tmp / "build" / "workspace-state.json"
        ws.parent.mkdir(parents=True)
        ws.write_text(
            json.dumps(
                {
                    "object": {
                        "dependencies": [
                            {
                                "packageRef": {
                                    "identity": "swift-rs",
                                    "kind": "remoteSourceControl",
                                    "location": URL,
                                },
                                "state": {
                                    "checkoutState": {"revision": REV, "version": VER},
                                },
                            },
                            {
                                "packageRef": {
                                    "identity": "evil",
                                    "kind": "remoteSourceControl",
                                    "location": "https://github.com/example/evil",
                                },
                                "state": {
                                    "checkoutState": {"revision": "1234", "version": "0.1.0"},
                                },
                            },
                        ]
                    }
                }
            ),
            encoding="utf-8",
        )
        res = run(
            "verify",
            "--pins", PINS,
            "--marker", str(marker),
            "--journal", str(journal),
            "--search-root", str(tmp / "build"),
        )
        assert res.returncode != 0
        assert "https://github.com/example/evil" in res.stderr, res.stderr
    print("ok   verify rejects unexpected remote dependency")


def main() -> int:
    test_seed_identity_and_restore_preserves_existing_and_cleans_external()
    test_verify_rejects_untouched_prewritten_seeds_alone()
    test_verify_passes_with_workspace_state_and_untouched_seed()
    test_verify_rejects_wrong_revision_in_workspace_state()
    test_verify_accepts_build_rewritten_v1_lockfile()
    test_verify_rejects_unexpected_remote_dependency()
    return 0


if __name__ == "__main__":
    sys.exit(main())
