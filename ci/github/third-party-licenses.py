#!/usr/bin/env python3
"""The release bundles ship the third-party license notice, apps/desktop/licenses/THIRD-PARTY-LICENSES.txt
(docs/third-party-licenses.md).

  python3 -I ci/github/third-party-licenses.py VERSION PATH...

VERSION is the build's (release-version.sh). PATH is an .AppImage, a .deb, a built or installed app's executable, or an unpacked bundle's directory. Fails when one
holds no notice, or another than this checkout's. An AppImage and a .deb must also hold no library the notice does not
know (index.json's bundledFiles, which name the package each comes from): the runner's packages decide what they carry.
In a final version, X.Y.Z, such a library is a warning: a stable release is the exact commit of a published candidate,
so a runner image that gained one in between could not be answered without another candidate.

release-stage.sh (.deb, .AppImage), release-build-facts.sh (the macOS and Windows apps as a user gets them) and
flatpak-bundle.sh run it, so every release build does.
"""

import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

LICENSES = pathlib.Path(__file__).resolve().parents[2] / "apps/desktop/licenses"
NAME = "THIRD-PARTY-LICENSES.txt"
CACHES = {"giomodule.cache", "immodules.cache", "loaders.cache"}


def unpack(path: pathlib.Path, into: pathlib.Path) -> pathlib.Path:
    if path.name.endswith(".deb"):
        subprocess.run(["dpkg-deb", "-x", path, into], check=True)
        return into
    copy = into / "app.AppImage"
    shutil.copy(path, copy)
    copy.chmod(0o755)
    subprocess.run([copy, "--appimage-extract"], cwd=into, check=True, stdout=subprocess.DEVNULL)
    return into / "squashfs-root"


def notices(path: pathlib.Path) -> list[pathlib.Path]:
    if path.is_dir():
        return sorted(path.rglob(NAME))
    # Beside the executable (Windows, and cargo's own output), or in the .app's Resources.
    return [p for p in (path.parent / NAME, path.parent.parent / "Resources" / NAME) if p.is_file()]


def problems(path: pathlib.Path) -> tuple[list[str], list[str]]:
    """What is wrong with the notice, and the libraries it does not cover."""
    if not path.exists():
        return [f"{path}: no such file"], []
    if path.is_file() and path.name.endswith((".deb", ".AppImage")):
        with tempfile.TemporaryDirectory() as tmp:
            root = unpack(path, pathlib.Path(tmp))
            known = set(json.loads((LICENSES / "index.json").read_text(encoding="utf-8"))["bundledFiles"]) | CACHES | {NAME}
            unknown = sorted({p.name for p in (root / "usr/lib").rglob("*") if p.is_file() or p.is_symlink()} - known)
            return [e.replace(str(root), path.name) for e in problems(root)[0]], [
                f"{path.name}: bundles {name}, which the third-party license notice does not cover" for name in unknown]
    found = notices(path)
    if not found:
        return [f"{path}: ships no {NAME}"], []
    expected = (LICENSES / NAME).read_bytes()
    return [f"{p}: not this checkout's notice" for p in found if p.read_bytes() != expected], []


def main() -> int:
    version, paths = "".join(sys.argv[1:2]), [pathlib.Path(a) for a in sys.argv[2:]]
    if not paths or not re.match(r"[0-9]+\.[0-9]+\.[0-9]+(?:-|$)", version):
        print("usage: third-party-licenses.py VERSION PATH...", file=sys.stderr)
        return 2
    final = re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version) is not None
    failed = False
    for path in paths:
        errors, uncovered = problems(path)
        if final:
            for w in uncovered:
                print(f"::warning::third-party-licenses: {w}: cover it before the next release (docs/third-party-licenses.md)", file=sys.stderr)
        else:
            errors += uncovered
        failed |= bool(errors)
        for e in errors:
            print(f"::error::third-party-licenses: {e} (docs/third-party-licenses.md)", file=sys.stderr)
        if not errors:
            print(f"third-party-licenses: {path.name} ships the notice", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
