#!/usr/bin/env python3
"""release.yml (android): a CycloneDX 1.5 SBOM of the Maven libraries packed into the APK.

  python3 -I ci/github/android-gradle-sbom.py GRADLE_PROJECT VERSION OUT_FILE

Runs `gradlew :app:dependencies` for the universalReleaseRuntimeClasspath (what the release APK packs) in GRADLE_PROJECT
after a build, and lists every resolved Maven module with its purl and the SHA-256s that
gradle/verification-metadata.xml pins for its .aar/.jar. The Tauri plugins' Android modules (`project :tauri-…`) are
the Rust crates' own Kotlin, listed by the Rust SBOM with their crates. The Rust SBOM (`--target all`) already covers
the phone library's Rust dependencies and the npm SBOM the renderer; this file covers what neither does. Stable for a
commit: the timestamp is SOURCE_DATE_EPOCH, there is no serial number and the components are sorted.
"""

import datetime
import json
import os
import pathlib
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

CONFIG = "universalReleaseRuntimeClasspath"
# "+--- g:n:1.0", "\--- g:n:1.0 -> 1.1 (*)", "+--- g:n:{strictly 1.0} -> 1.0 (c)", "+--- g:n -> 1.0".
LINE = re.compile(r"^[| ]*[+\\]--- (?P<coord>[^\s{]+(?:\{[^}]*\})?)(?: -> (?P<to>[^\s]+))?(?: \((?:\*|c|n)\))?$")


def main() -> int:
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    project, version, out = pathlib.Path(sys.argv[1]), sys.argv[2], pathlib.Path(sys.argv[3])
    tree = subprocess.run(
        ["./gradlew", "-q", "--console=plain", ":app:dependencies", "--configuration", CONFIG],
        cwd=project, check=True, capture_output=True, text=True,
    ).stdout
    modules = set()
    for line in tree.splitlines():
        m = LINE.match(line.rstrip())
        if not m or m.group("coord").startswith("project"):
            continue
        parts = m.group("coord").split(":", 2)
        if len(parts) < 2:
            continue
        group, name = parts[0], parts[1]
        declared = ":".join(parts[2:]) if len(parts) > 2 else ""
        if declared.startswith("{"):  # {strictly 1.0} / {prefer 1.0}
            declared = declared.strip("{}").split()[-1]
        ver = m.group("to") or declared
        if ":" in ver:  # "group:name:version -> other:name:version"
            group, name, ver = ver.split(":")[:3]
        if ver:
            modules.add((group, name, ver))
    if not modules:
        sys.exit(f"::error::android-gradle-sbom: no modules in {CONFIG}:\n{tree}")

    ns = {"v": "https://schema.gradle.org/dependency-verification"}
    pins = {}
    meta = ET.parse(project / "gradle" / "verification-metadata.xml").getroot()
    for comp in meta.iterfind(".//v:components/v:component", ns):
        key = (comp.get("group"), comp.get("name"), comp.get("version"))
        # The module's code (.aar/.jar); a platform (BOM) has only its .pom.
        arts = {art.get("name", ""): art.find("v:sha256", ns) for art in comp.iterfind("v:artifact", ns)}
        code = [n for n in arts if n.endswith((".aar", ".jar"))] or [n for n in arts if n.endswith(".pom")]
        for n in sorted(code):
            if arts[n] is not None:
                pins.setdefault(key, []).append({"alg": "SHA-256", "content": arts[n].get("value")})
    components = []
    for group, name, ver in sorted(modules):
        purl = f"pkg:maven/{group}/{name}@{ver}"
        comp = {"type": "library", "bom-ref": purl, "group": group, "name": name, "version": ver, "purl": purl}
        if (group, name, ver) in pins:
            comp["hashes"] = pins[(group, name, ver)]
        components.append(comp)

    epoch = int(os.environ.get("SOURCE_DATE_EPOCH") or subprocess.run(
        ["git", "-C", str(project), "log", "-1", "--format=%ct"], check=True, capture_output=True, text=True).stdout)
    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "timestamp": datetime.datetime.fromtimestamp(epoch, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "component": {"type": "application", "bom-ref": "org.dash.wallet.mobile", "name": "DashPay (Android)",
                          "version": version, "description": f"Maven libraries in the release APK ({CONFIG})"},
        },
        "components": components,
    }
    out.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n")
    text = out.read_text()
    for local in (str(project.resolve().parents[3]), os.environ.get("HOME", "/nonexistent"), "file:///"):
        if local in text:
            sys.exit(f"::error::android-gradle-sbom: {out} holds a machine-local path ({local})")
    print(f"android-gradle-sbom: {out} ({len(components)} components, {sum('hashes' in c for c in components)} with pinned hashes)",
          file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
