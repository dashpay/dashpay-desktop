#!/usr/bin/env python3
"""Tests the pinned AppImage runtime: the pin, ci/github/appimage-runtime.py, the release wiring
(LDAI_RUNTIME_FILE), and that nothing else builds an AppImage or fetches an unpinned runtime."""

import hashlib
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
failures = []


def check(name, ok):
    print(f"{'ok' if ok else 'FAIL'}: {name}")
    if not ok:
        failures.append(name)


def read_pin(path):
    return dict(line.split("=", 1) for line in path.read_text().splitlines() if line and not line.startswith("#"))


# --- The pin: a tagged type2-runtime release, its URL and SHA-256, in one file.
pin = read_pin(HERE / "appimage-runtime.pin")
version = pin.get("APPIMAGE_RUNTIME_VERSION", "")
check("the pin names a tagged type2-runtime release, not continuous", re.fullmatch(r"\d{8}", version) is not None)
check("the pin URL is that release's x86_64 runtime",
      pin.get("APPIMAGE_RUNTIME_URL") == f"https://github.com/AppImage/type2-runtime/releases/download/{version}/runtime-x86_64")
check("the pin has a SHA-256", re.fullmatch(r"[0-9a-f]{64}", pin.get("APPIMAGE_RUNTIME_SHA256", "")) is not None)
tools = (HERE / "tauri-appimage-tools.sh").read_text()
check("tauri-appimage-tools.sh reads the pin", '. "$root/ci/github/appimage-runtime.pin"' in tools)
check("tauri-appimage-tools.sh fetches the runtime as a required, verified tool",
      'place required "$runtime" "$APPIMAGE_RUNTIME_URL" "$APPIMAGE_RUNTIME_SHA256"' in tools)
check("tauri-appimage-tools.sh prints LDAI_RUNTIME_FILE", "printf 'LDAI_RUNTIME_FILE=%s\\n' \"$tools/$runtime\"" in tools)


# --- appimage-runtime.py against a small ELF64 runtime with the sections appimagetool fills in.
def fake_runtime(text):
    sections = [(b".text", text), (b".digest_md5", bytes(16)), (b".upd_info", bytes(1024)),
                (b".sha256_sig", bytes(1024)), (b".sig_key", bytes(8192))]
    names = b"\0" + b"".join(n + b"\0" for n, _ in sections) + b".shstrtab\0"
    body, headers, offset, name_at = b"", [bytes(64)], 64, 1
    for name, data in sections:
        headers.append(struct.pack("<IIQQQQIIQQ", name_at, 1, 3, 0, offset, len(data), 0, 0, 1, 0))
        body, offset, name_at = body + data, offset + len(data), name_at + len(name) + 1
    headers.append(struct.pack("<IIQQQQIIQQ", name_at, 3, 0, 0, offset, len(names), 0, 0, 1, 0))
    shoff = offset + len(names)
    header = b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack(
        "<HHIQQQIHHHHHH", 3, 62, 1, 0, 0, shoff, 0, 64, 0, 0, 64, len(headers), len(headers) - 1)
    return header + body + names + b"".join(headers)


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    (work / "ci").mkdir()
    shutil.copy(HERE / "appimage-runtime.py", work / "ci")
    runtime = fake_runtime(bytes(range(256)))
    (work / "runtime").write_bytes(runtime)
    (work / "ci/appimage-runtime.pin").write_text(
        f"APPIMAGE_RUNTIME_VERSION=20990101\nAPPIMAGE_RUNTIME_URL=x\n"
        f"APPIMAGE_RUNTIME_SHA256={hashlib.sha256(runtime).hexdigest()}\n")

    def run(mode, path, runtime_file=str(work / "runtime")):
        env = {k: v for k, v in os.environ.items() if k != "LDAI_RUNTIME_FILE"}
        if runtime_file is not None:
            env["LDAI_RUNTIME_FILE"] = runtime_file
        r = subprocess.run([sys.executable, "-I", str(work / "ci/appimage-runtime.py"), mode, path],
                           env=env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    rc, out = run("file", str(work / "runtime"))
    check("file: the pinned runtime passes", rc == 0)
    rc, out = run("file", "")
    check("file: an unset LDAI_RUNTIME_FILE fails", rc != 0 and "LDAI_RUNTIME_FILE is not set" in out)
    rc, out = run("file", str(work / "missing"))
    check("file: a missing runtime fails", rc != 0 and "is missing" in out)
    (work / "other").write_bytes(fake_runtime(bytes(255) + b"\1"))
    rc, out = run("file", str(work / "other"))
    check("file: a runtime with another SHA-256 fails", rc != 0 and "SHA-256 mismatch" in out)

    def image(name, data):
        (work / name).write_bytes(data)
        return str(work / name)

    payload = b"hsqs" + bytes(60)
    rc, out = run("appimage", image("same.AppImage", runtime + payload))
    check("appimage: an AppImage on the pinned runtime passes", rc == 0 and "embeds type2-runtime 20990101" in out)
    filled = bytearray(runtime)
    filled[64 + 256:64 + 256 + 16] = b"\xab" * 16
    filled[64 + 256 + 16 + 5] = 0x41
    rc, out = run("appimage", image("filled.AppImage", bytes(filled) + payload))
    check("appimage: the digest and update-information sections may differ", rc == 0)
    changed = bytearray(runtime)
    changed[64 + 10] ^= 0xFF
    rc, out = run("appimage", image("changed.AppImage", bytes(changed) + payload))
    check("appimage: another runtime fails", rc != 0 and "does not start with type2-runtime 20990101" in out)
    rc, out = run("appimage", image("short.AppImage", runtime))
    check("appimage: a file no larger than the runtime fails", rc != 0)
    rc, out = run("appimage", str(work / "same.AppImage"), runtime_file=None)
    check("appimage: an unset LDAI_RUNTIME_FILE fails", rc != 0 and "LDAI_RUNTIME_FILE is not set" in out)
    (work / "runtime").write_bytes(runtime + b"\0")
    rc, out = run("appimage", str(work / "same.AppImage"))
    check("appimage: an altered pinned runtime file fails", rc != 0 and "SHA-256 mismatch" in out)

# --- The release build: the tools step exports LDAI_RUNTIME_FILE, the build step refuses to start without
# the verified runtime, and the built AppImage is checked before its launch and upload.
release = (ROOT / ".github/workflows/release.yml").read_text()
job = re.search(r"^  linux:\n(.*?)(?=^  [\w-]+:\n)", release, re.M | re.S)
linux = job.group(1) if job else ""
tools_at = linux.find('ci/github/tauri-appimage-tools.sh >> "$GITHUB_ENV"')
verify_at = linux.find('python3 -I ../../ci/github/appimage-runtime.py file "${LDAI_RUNTIME_FILE:-}"\n')
build_at = linux.find("../../ci/github/tauri-build.sh --bundles appimage,deb")
stage_at = linux.find("name: Stage the bundles")
embed_at = linux.find('run: python3 -I ci/github/appimage-runtime.py appimage "$APPIMAGE"')
launch_at = linux.find("ci/github/linux-release-launch.sh")
check("release.yml: the tools step writes LDAI_RUNTIME_FILE to $GITHUB_ENV", tools_at >= 0)
check("release.yml: the AppImage build verifies the runtime right before tauri-build.sh",
      0 <= tools_at < verify_at < build_at and "\n      - " not in linux[verify_at:build_at])
check("release.yml: the staged AppImage is checked for the pinned runtime before its launch",
      0 <= build_at < stage_at < embed_at < launch_at)
check("release.yml: script-tests runs this test", "- run: python3 -I ci/github/appimage-runtime-test.py" in release)

# --- No other path builds an AppImage or fetches a runtime.
sources = [p for p in [*ROOT.glob(".github/workflows/*.y*ml"), *ROOT.glob(".github/actions/*/action.y*ml"),
                       *ROOT.glob("ci/**/*"), *ROOT.glob("scripts/**/*"), *ROOT.glob("packaging/**/*"),
                       *ROOT.glob("regtest/**/*"), *ROOT.glob("apps/desktop/scripts/*"),
                       ROOT / "apps/desktop/package.json", *ROOT.glob("rust/crates/dw-app/tauri*.json")]
           if p.is_file() and "__pycache__" not in p.parts]
own = {HERE / "appimage-runtime.pin", HERE / "appimage-runtime.py", Path(__file__).resolve()}
for path in sorted(sources):
    if path in own:
        continue
    try:
        text = path.read_text()
    except (UnicodeDecodeError, OSError):
        continue
    rel = path.relative_to(ROOT)
    if rel == Path("apps/desktop/scripts/licenses-packages.py"):
        # A development tool that names two repositories' pages as sources in the license notice: the bare page, in
        # quotes, is no download. Any longer URL there still fails.
        text = re.sub(r'"https://github\.com/AppImage/(?:type2-runtime|AppImageKit)"', '""', text)
    for no, line in enumerate(text.splitlines(), 1):
        marker = {".sh": "#", ".yml": "#", ".yaml": "#", "": "#", ".mjs": "//", ".js": "//"}.get(path.suffix)
        code = line.split(marker, 1)[0] if marker else line
        if re.search(r"https?://\S*(?:type2-runtime|AppImageKit|appimagetool|/runtime-(?:fuse\d-)?[\w]+\b)", line):
            check(f"{rel}:{no} fetches an AppImage runtime outside appimage-runtime.pin", False)
        if re.search(r"\bappimagetool\b", code):
            check(f"{rel}:{no} runs appimagetool directly, without the pinned runtime", False)
        if path.name.endswith(("-test.sh", "-test.py")):
            continue
        if (re.search(r"(?<!\{)LDAI_RUNTIME_FILE(?:\s*=|:\s)|export\s+LDAI_RUNTIME_FILE", code)
                and path.name != "tauri-appimage-tools.sh"):
            check(f"{rel}:{no} sets LDAI_RUNTIME_FILE outside tauri-appimage-tools.sh", False)
        if re.search(r"tauri(?:-build\.sh| build)\b", code) and "name:" not in code and path.name != "tauri-build.sh":
            bundles = re.search(r"(?:--bundles|-b)[ =](\S+)", code)
            if not bundles and "--no-bundle" not in code:
                check(f"{rel}:{no} runs tauri build without --bundles (the default targets include appimage)", False)
            elif bundles and "$" in bundles.group(1) and re.search(r"=\s*['\"]?appimage", text, re.I):
                check(f"{rel}:{no} may build an AppImage through a variable --bundles value", False)
            elif bundles and "appimage" in bundles.group(1).lower() and (
                    rel.as_posix() != ".github/workflows/release.yml" or "tauri-build.sh --bundles appimage,deb" not in code
                    or release.count("--bundles appimage") != 1 or "--bundles appimage" not in linux):
                check(f"{rel}:{no} builds an AppImage outside the release linux job", False)

if failures:
    sys.exit(f"{len(failures)} failure(s)")
print("The AppImage runtime is pinned, verified and the only one the release build embeds")
