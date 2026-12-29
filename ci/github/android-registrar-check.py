#!/usr/bin/env python3
"""release.yml (android): ComponentDiscovery can create every registrar a release APK's manifest names.

    python3 -I ci/github/android-registrar-check.py APK

A `<service>` whose name ends in ComponentDiscoveryService (Firebase's, or ML Kit's MlKitComponentDiscoveryService)
lists its registrars as meta-data, `com.google.firebase.components:<class>` = `com.google.firebase.components.
ComponentRegistrar`, and ComponentDiscovery creates each by its no-argument constructor, by reflection. R8 does not
keep a class for a meta-data value, and in full mode a member-less `-keep class` keeps no constructor; a registrar
without one fails at every launch ("Could not instantiate … NoSuchMethodException <init>").

Reads the APK's manifest with aapt2 and every classes*.dex with dexdump (ANDROID_BUILD_TOOLS, from
ci/github/android-sdk.sh) and fails when a registrar named that way is missing from the dex or has no `<init>()V`. It
fails closed: a tool that is missing or fails, a manifest it cannot read, or an APK without a dex is an error.
"""

import os
import re
import subprocess
import sys
import tempfile
import zipfile

KEY = "com.google.firebase.components:"
VALUE = "com.google.firebase.components.ComponentRegistrar"
ATTR = re.compile(r'A: http://schemas\.android\.com/apk/res/android:(name|value)\(0x[0-9a-f]+\)="([^"]*)"')

apk = ""


def fail(message: str) -> None:
    print(f"::error::android-registrar-check: {os.path.basename(apk)}: {message}", file=sys.stderr)
    sys.exit(1)


def run(tool: str, *args: str) -> str:
    try:
        done = subprocess.run([tool, *args], check=False, capture_output=True, text=True, errors="replace")
    except OSError as e:
        fail(f"cannot run {tool}: {e}")
    if done.returncode != 0:
        fail(f"{os.path.basename(tool)} failed ({done.returncode}): {done.stderr.strip()[:500]}")
    return done.stdout


def registrars(tools: str) -> list[str]:
    """The registrars named by the meta-data of the manifest's ComponentDiscoveryService services."""
    tree = run(os.path.join(tools, "aapt2"), "dump", "xmltree", "--file", "AndroidManifest.xml", apk)
    if not re.search(r"^\s*E: manifest \(", tree, re.MULTILINE):
        fail("aapt2 gave no <manifest> element")
    found = []
    path: list[tuple[int, str]] = []  # (indent, element) of the open elements
    service_ok = False
    meta: dict[str, str] = {}

    def close_meta() -> None:
        if meta.get("name", "").startswith(KEY) and meta.get("value") == VALUE and service_ok:
            found.append(meta["name"][len(KEY):])
        meta.clear()

    for line in tree.splitlines():
        indent = len(line) - len(line.lstrip())
        text = line.strip()
        if text.startswith("E: "):
            if path and path[-1][1] == "meta-data":
                close_meta()
            while path and path[-1][0] >= indent:
                path.pop()
            element = text[3:].split(" ", 1)[0]
            path.append((indent, element))
            if element == "service":
                service_ok = False
            continue
        m = ATTR.match(text)
        if not m or not path:
            continue
        element = path[-1][1]
        if element == "service" and m.group(1) == "name":
            service_ok = m.group(2).endswith("ComponentDiscoveryService")
        elif element == "meta-data" and len(path) >= 2 and path[-2][1] == "service":
            meta[m.group(1)] = m.group(2)
    if path and path[-1][1] == "meta-data":
        close_meta()
    if not found and ("ComponentDiscoveryService" in tree or KEY in tree):
        fail("manifest mentions ComponentDiscoveryService or Firebase components, "
             "but 0 registrars were parsed (aapt2 xmltree output format may have changed)")
    return sorted(set(found))


def constructible(tools: str) -> tuple[set[str], set[str]]:
    """Classes defined in the APK's dex files, and those with a no-argument constructor (dotted names)."""
    classes, with_init = set(), set()
    try:
        z = zipfile.ZipFile(apk)
    except (OSError, zipfile.BadZipFile) as e:
        fail(f"cannot open: {e}")
    with z, tempfile.TemporaryDirectory() as tmp:
        dexes = [n for n in z.namelist() if re.fullmatch(r"classes\d*\.dex", n)]
        if not dexes:
            fail("has no classes.dex")
        for n in dexes:
            out = run(os.path.join(tools, "dexdump"), z.extract(n, tmp))
            cls, method = None, None
            for line in out.splitlines():
                m = re.match(r"\s*Class descriptor\s*:\s*'L(.+);'", line)
                if m:
                    cls, method = m.group(1).replace("/", "."), None
                    classes.add(cls)
                    continue
                m = re.match(r"\s*name\s*:\s*'(.+)'", line)
                if m:
                    method = m.group(1)
                    continue
                m = re.match(r"\s*type\s*:\s*'(.+)'", line)
                if m and cls and method == "<init>" and m.group(1) == "()V":
                    with_init.add(cls)
    if not classes:
        fail("dexdump listed no classes")
    return classes, with_init


def main() -> None:
    global apk
    if len(sys.argv) != 2:
        print(f"usage: {sys.argv[0]} APK", file=sys.stderr)
        sys.exit(2)
    apk = sys.argv[1]
    tools = os.environ.get("ANDROID_BUILD_TOOLS")
    if not tools:
        fail("ANDROID_BUILD_TOOLS is not set (ci/github/android-sdk.sh)")
    named = registrars(tools)
    classes, with_init = constructible(tools)
    bad = []
    for r in named:
        state = "kept" if r in with_init else ("no <init>()" if r in classes else "not in the dex")
        print(f"android-registrar-check: {r}: {state}")
        if state != "kept":
            bad.append(f"{r} ({state})")
    if bad:
        fail("ComponentDiscovery cannot create " + ", ".join(bad) + ": keep the no-argument constructor"
             " (rust/crates/dw-app/gen/android/app/proguard-rules.pro)")
    print(f"android-registrar-check: {len(named)} registrar(s) named, each with its no-argument constructor")


if __name__ == "__main__":
    main()
