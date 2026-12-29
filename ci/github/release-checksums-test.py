#!/usr/bin/env python3
"""Tests for ci/github/release-checksums.py."""

import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "release-checksums.py"
VERSION = "1.0.0-rc.42"


def make_artifacts(root: pathlib.Path, spec: dict[str, list[str]]) -> None:
    for art, files in spec.items():
        d = root / art
        d.mkdir(parents=True, exist_ok=True)
        for name in files:
            p = d / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(f"{art}:{name}\n".encode("utf-8"))


def base_spec() -> dict[str, list[str]]:
    v = VERSION
    return {
        "dist-macos": [f"dashpay-desktop-{v}-macos-universal.dmg"],
        "dist-windows": [f"dashpay-desktop-{v}-windows-x64-setup.exe"],
        "dist-linux": [
            f"dashpay-desktop-{v}-linux-amd64.deb",
            f"dashpay-desktop-{v}-linux-x86_64.AppImage",
        ],
        "dist-flatpak": [f"dashpay-desktop-{v}-linux-x86_64.flatpak"],
        "dist-sbom": [
            f"dashpay-desktop-{v}-sbom-npm.cdx.json",
            f"dashpay-desktop-{v}-sbom-rust.cdx.json",
        ],
        "dist-android": [
            f"dashpay-mobile-{v}-android-arm64.apk",
            f"dashpay-mobile-{v}-android-sbom-gradle.cdx.json",
        ],
        "dist-ios": [f"dashpay-mobile-{v}-ios-arm64.ipa"],
    }


def run_case(spec: dict[str, list[str]], env_extra: dict[str, str]):
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        arts = tmp / "artifacts"
        out = tmp / "release"
        gh_out = tmp / "gh_output"
        arts.mkdir()
        make_artifacts(arts, spec)
        env = {
            "PATH": os.environ.get("PATH", ""),
            "GITHUB_OUTPUT": str(gh_out),
            "FLATPAK_RESULT": "success",
            "MOBILE": "true",
            "SIGN_ANDROID": "true",
            "IOS_RESULT": "success",
            "ANDROID_RESULT": "success",
            "ANDROID_SIGN_RESULT": "success",
            "ANDROID_SIGN_CONFIGURED": "true",
            "ANDROID_SIGNED": "true",
            **env_extra,
        }
        r = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(arts), str(out), VERSION],
            env=env,
            capture_output=True,
            text=True,
        )
        outputs = {}
        if gh_out.exists():
            for line in gh_out.read_text(encoding="utf-8").splitlines():
                k, _, val = line.partition("=")
                outputs[k] = val
        staged = sorted(p.name for p in out.iterdir()) if out.exists() else []
        return r, outputs, staged


def main() -> int:
    failures = 0

    def check(name: str, ok: bool, detail: str = "") -> None:
        nonlocal failures
        if ok:
            print(f"ok   {name}")
        else:
            print(f"FAIL {name}: {detail}", file=sys.stderr)
            failures += 1

    # 1. All 7 artifacts succeed (10 files + SHA256SUMS).
    r, out, staged = run_case(base_spec(), {})
    check(
        "all 7 artifacts succeed",
        r.returncode == 0
        and len(staged) == 11
        and "SHA256SUMS" in staged
        and out == {"flatpak_missing": "false", "ios_missing": "", "android_missing": ""},
        r.stderr + str(out) + str(staged),
    )

    # 2. Flatpak failed: its leftover artifact is excluded, 6 desktop + 3 phone = 9 files + SHA256SUMS.
    r, out, staged = run_case(base_spec(), {"FLATPAK_RESULT": "failure"})
    check(
        "failed flatpak excluded",
        r.returncode == 0
        and len(staged) == 10
        and out["flatpak_missing"] == "true"
        and not any(f.endswith(".flatpak") for f in staged),
        r.stderr + str(out),
    )

    # 3. Unknown dist-* artifact rejected.
    s = base_spec()
    s["dist-evil"] = [f"dashpay-desktop-{VERSION}-windows-x64-setup.exe"]
    r, _, _ = run_case(s, {})
    check("unknown artifact rejected", r.returncode != 0 and "unexpected artifact" in r.stderr, r.stderr)

    # 4. Cross-artifact file smuggle rejected (e.g. dist-ios tries to supply macOS dmg).
    s = base_spec()
    s["dist-ios"].append(f"dashpay-desktop-{VERSION}-macos-universal.dmg")
    r, _, _ = run_case(s, {})
    check("extra file in dist-ios rejected", r.returncode != 0 and "dist-ios: expected files" in r.stderr, r.stderr)

    # 5. Wrong version filename rejected.
    s = base_spec()
    s["dist-macos"] = ["dashpay-desktop-9.9.9-macos-universal.dmg"]
    r, _, _ = run_case(s, {})
    check("wrong version filename rejected", r.returncode != 0 and "dist-macos: expected files" in r.stderr, r.stderr)

    # 6. Android unconfigured excludes dist-android and reports unconfigured.
    s = base_spec()
    del s["dist-android"]
    r, out, staged = run_case(
        s,
        {"ANDROID_SIGN_RESULT": "success", "ANDROID_SIGN_CONFIGURED": "false", "ANDROID_SIGNED": "false"},
    )
    check(
        "android unconfigured sets android_missing=unconfigured",
        r.returncode == 0 and out["android_missing"] == "unconfigured" and not any("android" in f for f in staged),
        r.stderr + str(out),
    )

    # 7. dist-ios present when MOBILE=false rejected.
    s = base_spec()
    del s["dist-android"]
    r, _, _ = run_case(
        s,
        {"MOBILE": "false", "SIGN_ANDROID": "false", "IOS_RESULT": "skipped", "ANDROID_SIGN_RESULT": "skipped"},
    )
    check("dist-ios when MOBILE=false rejected", r.returncode != 0 and "MOBILE is not true" in r.stderr, r.stderr)

    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
