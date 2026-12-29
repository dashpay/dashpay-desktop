#!/usr/bin/env python3
"""release.yml (checksums): validate each downloaded dist-* artifact separately and write SHA256SUMS.

    python3 -I ci/github/release-checksums.py ARTIFACTS_DIR OUT_DIR VERSION

Downloads in release.yml use `merge-multiple: false`, placing each `dist-*` artifact in its own subdirectory of
ARTIFACTS_DIR. This script accepts only the known artifacts (`dist-macos`, `dist-windows`, `dist-linux`,
`dist-flatpak`, `dist-sbom`, `dist-android`, `dist-ios`), requires every included artifact to contain only its
exact expected file names for VERSION (no subdirectories, symlinks, extra files or missing files), refuses any
duplicate file name across artifacts, copies the files into OUT_DIR, writes and verifies `SHA256SUMS`, and appends
`flatpak_missing`, `ios_missing` and `android_missing` to `$GITHUB_OUTPUT`.
"""

import hashlib
import os
import pathlib
import shutil
import sys

KNOWN_ARTIFACTS = (
    "dist-macos",
    "dist-windows",
    "dist-linux",
    "dist-flatpak",
    "dist-sbom",
    "dist-android",
    "dist-ios",
)


def fail(msg: str) -> None:
    print(f"::error::release-checksums: {msg}", file=sys.stderr)
    sys.exit(1)


def expected_files(version: str) -> dict[str, list[str]]:
    return {
        "dist-macos": [f"dashpay-desktop-{version}-macos-universal.dmg"],
        "dist-windows": [f"dashpay-desktop-{version}-windows-x64-setup.exe"],
        "dist-linux": [
            f"dashpay-desktop-{version}-linux-amd64.deb",
            f"dashpay-desktop-{version}-linux-x86_64.AppImage",
        ],
        "dist-flatpak": [f"dashpay-desktop-{version}-linux-x86_64.flatpak"],
        "dist-sbom": [
            f"dashpay-desktop-{version}-sbom-npm.cdx.json",
            f"dashpay-desktop-{version}-sbom-rust.cdx.json",
        ],
        "dist-android": [
            f"dashpay-mobile-{version}-android-arm64.apk",
            f"dashpay-mobile-{version}-android-sbom-gradle.cdx.json",
        ],
        "dist-ios": [f"dashpay-mobile-{version}-ios-arm64.ipa"],
    }


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def collect_artifact_files(art_dir: pathlib.Path, want: list[str]) -> list[pathlib.Path]:
    entries = sorted(art_dir.iterdir(), key=lambda p: p.name)
    got_names = []
    for entry in entries:
        if entry.is_symlink() or not entry.is_file():
            fail(f"{art_dir.name}: contains non-file entry {entry.name!r}")
        got_names.append(entry.name)
    if got_names != sorted(want):
        fail(f"{art_dir.name}: expected files {sorted(want)}, found {got_names}")
    return entries


def main() -> None:
    if len(sys.argv) != 4:
        print(f"usage: {sys.argv[0]} ARTIFACTS_DIR OUT_DIR VERSION", file=sys.stderr)
        sys.exit(2)

    artifacts_dir = pathlib.Path(sys.argv[1])
    out_dir = pathlib.Path(sys.argv[2])
    version = sys.argv[3]
    if not version or "/" in version or "\\" in version:
        fail(f"invalid version {version!r}")
    if not artifacts_dir.is_dir():
        fail(f"artifacts directory does not exist: {artifacts_dir}")

    # Refuse any unexpected artifact directory or stray file under ARTIFACTS_DIR.
    present: dict[str, pathlib.Path] = {}
    for entry in sorted(artifacts_dir.iterdir(), key=lambda p: p.name):
        if entry.is_symlink() or not entry.is_dir():
            fail(f"unexpected non-directory entry in artifacts dir: {entry.name!r}")
        if entry.name not in KNOWN_ARTIFACTS:
            fail(f"unexpected artifact {entry.name!r} (allowed: {', '.join(KNOWN_ARTIFACTS)})")
        present[entry.name] = entry

    flatpak_result = os.environ.get("FLATPAK_RESULT", "")
    mobile = os.environ.get("MOBILE", "")
    sign_android = os.environ.get("SIGN_ANDROID", "")
    ios_result = os.environ.get("IOS_RESULT", "")
    android_result = os.environ.get("ANDROID_RESULT", "")
    android_sign_result = os.environ.get("ANDROID_SIGN_RESULT", "")
    android_sign_configured = os.environ.get("ANDROID_SIGN_CONFIGURED", "")
    android_signed = os.environ.get("ANDROID_SIGNED", "")

    included = ["dist-macos", "dist-windows", "dist-linux", "dist-sbom"]

    if flatpak_result == "success":
        included.append("dist-flatpak")
        flatpak_missing = "false"
    else:
        flatpak_missing = "true"
        print(
            f"::warning::The flatpak job's result is {flatpak_result}: "
            "SHA256SUMS lists the six other files, and this build publishes without the Linux Flatpak"
        )

    ios_missing = ""
    if mobile == "true" and ios_result == "success" and "dist-ios" in present:
        included.append("dist-ios")
    elif mobile == "true":
        ios_missing = "1"
        print(f"::warning::The ios job's result is {ios_result}: this build has no iOS IPA")

    android_missing = ""
    if android_sign_result == "success" and android_signed == "true":
        included.append("dist-android")
    elif sign_android == "true":
        android_missing = "unconfigured" if android_sign_configured == "false" else "failed"
        print(
            f"::warning::No Android APK in this build: android {android_result}, "
            f"android-sign {android_sign_result} ({android_missing})"
        )

    # Refuse unexpected presence of a phone artifact when its build/signing wasn't even enabled.
    if mobile != "true" and "dist-ios" in present:
        fail("dist-ios artifact present when MOBILE is not true")
    if sign_android != "true" and "dist-android" in present:
        fail("dist-android artifact present when SIGN_ANDROID is not true")

    expected = expected_files(version)
    out_dir.mkdir(parents=True, exist_ok=True)
    for existing in out_dir.iterdir():
        fail(f"output directory {out_dir} is not empty (contains {existing.name!r})")

    seen_names: dict[str, str] = {}
    staged: list[pathlib.Path] = []
    for art_name in included:
        if art_name not in present:
            fail(f"missing required artifact {art_name!r}")
        for src in collect_artifact_files(present[art_name], expected[art_name]):
            if src.name in seen_names:
                fail(f"duplicate file name {src.name!r} in {seen_names[src.name]!r} and {art_name!r}")
            seen_names[src.name] = art_name
            dst = out_dir / src.name
            shutil.copy2(src, dst)
            staged.append(dst)

    staged.sort(key=lambda p: p.name.encode("utf-8"))
    lines = []
    for path in staged:
        digest = sha256_file(path)
        lines.append(f"{digest}  {path.name}\n")

    sums_path = out_dir / "SHA256SUMS"
    sums_path.write_text("".join(lines), encoding="utf-8")

    # Verify the written SHA256SUMS against the staged files.
    for line in sums_path.read_text(encoding="utf-8").splitlines():
        want_hex, name = line.split("  ", 1)
        got_hex = sha256_file(out_dir / name)
        if got_hex != want_hex:
            fail(f"SHA256SUMS verification mismatch for {name}: {got_hex} != {want_hex}")

    gh_out = os.environ.get("GITHUB_OUTPUT")
    if gh_out:
        with open(gh_out, "a", encoding="utf-8") as f:
            f.write(f"flatpak_missing={flatpak_missing}\n")
            f.write(f"ios_missing={ios_missing}\n")
            f.write(f"android_missing={android_missing}\n")

    print(sums_path.read_text(encoding="utf-8"), end="")


if __name__ == "__main__":
    main()
