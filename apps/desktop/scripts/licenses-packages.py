#!/usr/bin/env python3
"""Collect the licenses of what single release packages add to the app, for scripts/licenses.mjs --packages
(docs/third-party-licenses.md). A development tool: it downloads sources and runs an ubuntu:22.04 container.

  python3 -I scripts/licenses-packages.py APPIMAGE DEB OUT.json

APPIMAGE and DEB are a release's Linux bundles, whose files it lists; each file is traced to the Ubuntu 22.04
package it comes from (its Contents index) and that package's copyright file. WebKitGTK, the AppImage runtime, NSIS and
the Flathub modules are read from the sources the repository pins.
"""

import collections
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

REPO = pathlib.Path(__file__).resolve().parents[3]
GITHUB = "https://raw.githubusercontent.com"
LICENSE = re.compile(r"^(un)?licen[cs]e|^copying|^copyright|^notice|^patents", re.I)
# What the AppImage's files come from besides an Ubuntu package.
OWN = re.compile(r"^(libwebkit2gtk|libjavascriptcoregtk|WebKit(Web|Network)Process)")
CACHES = {"giomodule.cache", "immodules.cache", "loaders.cache", "gschemas.compiled"}
NOT_THE_PACKAGE = re.compile(
    r"(-dev|-cross|-snapshot|-dbg|-doc|-i386|-udeb)$|^(entangle|pristine-tar|libgtk2\.0-0|libgtk-4-1|gcc-|lib32|libx32|libn32|lib64|libwebkit|libjavascriptcoregtk)")
# Parts of WebKitGTK's sources the GTK build leaves out: tests, build tools, other platforms.
WEBKIT_UNBUILT = re.compile(
    r"/(gtest|unifdef|tests|tools|util|colorama|proguard|r8|turbine|android_system_sdk|flatbuffers)/|^(?!Source/)")

CONTENTS = r"""
import collections, glob, subprocess
names = set(open("/w/names").read().split("\n"))
with open("/w/hits", "w") as out:
    for index in glob.glob("/var/lib/apt/lists/*Contents-amd64*"):
        for line in subprocess.Popen(["/usr/lib/apt/apt-helper", "cat-file", index], stdout=subprocess.PIPE, text=True, errors="replace").stdout:
            path, _, where = line.rstrip().rpartition(" ")
            path = path.strip()
            if path.rsplit("/", 1)[-1] in names and path.startswith(("usr/", "lib/")):
                for package in where.split(","):
                    out.write(path + "\t" + package.rsplit("/", 1)[-1] + "\n")
"""
APT = "set -euo pipefail\nexport DEBIAN_FRONTEND=noninteractive\napt-get update -qq\n"
FIND = APT + "apt-get install -y -qq apt-file ca-certificates python3 > /dev/null\napt-file update > /dev/null\npython3 -I /w/contents.py\nchown -R \"$OWNER\" /w\n"
FETCH = APT + r"""
mkdir -p /tmp/debs /tmp/root /w/copyright && cd /tmp/debs && chmod 777 .
xargs apt-get download -qq < /w/packages
for f in *.deb; do
  dpkg-deb -x "$f" /tmp/root
  p=$(dpkg-deb -f "$f" Package); s=$(dpkg-deb -f "$f" Source)
  printf '%s\t%s\n' "$p" "${s:-$p}" >> /w/sources
done
while read -r p; do
  d=/tmp/root/usr/share/doc/$p
  # Documented by another package of its source (libatomic1 by gcc-12-base).
  if [ -L "$d" ] && [ ! -e "$d" ]; then
    apt-get download -qq "$(basename "$(readlink "$d")")"
    dpkg-deb -x "$(basename "$(readlink "$d")")"_*.deb /tmp/root
  fi
  if [ -e "$d/copyright" ]; then cat "$d/copyright" > "/w/copyright/$p"
  elif [ -e "$d/copyright.gz" ]; then zcat "$d/copyright.gz" > "/w/copyright/$p"
  else echo "no copyright file in $p" >&2; exit 1; fi
done < /w/packages
cp -rL /usr/share/common-licenses /w/common
chown -R "$OWNER" /w
"""


def run(*args, **kw):
    return subprocess.run(args, check=True, **kw)


def fetch(url):
    print(f"fetching {url}", file=sys.stderr)
    with urllib.request.urlopen(url, timeout=600) as r:
        return r.read()


def text(data):
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return data.decode("latin-1")


def pin(path, name):
    return re.search(rf"^{name}=(\S+)$", (REPO / path).read_text(), re.M)[1]


def verified(url, sha256):
    import hashlib

    data = fetch(url)
    got = hashlib.sha256(data).hexdigest()
    if got != sha256:
        sys.exit(f"{url}: SHA-256 {got}, pinned {sha256}")
    return data


def entry(name, *lines):
    return "\n    ".join([name, *lines])


def container(work, script):
    run("docker", "run", "--rm", "-e", f"OWNER={os.getuid()}:{os.getgid()}", "-v", f"{work}:/w", "ubuntu:22.04", "bash", "-c", script)


def ubuntu(work, appimage_root):
    """The Ubuntu packages behind the AppImage's files."""
    names = {p.name for p in (appimage_root / "usr/lib").rglob("*") if p.is_file() or p.is_symlink()}
    names |= {p.name for p in (appimage_root / "usr/share/glib-2.0").rglob("*") if p.is_file()}
    names -= CACHES
    names = {n for n in names if not OWN.match(n)}
    (work / "names").write_text("\n".join(sorted(names)))
    (work / "contents.py").write_text(CONTENTS)
    container(work, FIND)
    hits = collections.defaultdict(set)
    for line in (work / "hits").read_text().splitlines():
        path, package = line.split("\t")
        hits[path.rsplit("/", 1)[-1]].add((path, package))
    owner = {}
    for name in sorted(names):
        at = {p for path, p in hits[name] if "x86_64-linux-gnu" in path or path.startswith(("usr/share/", "usr/lib/girepository-1.0/"))}
        packages = sorted(p for p in at if not NOT_THE_PACKAGE.search(p)) or sorted(p for p in at if not p.startswith(("libwebkit", "libgtk-4")))
        if len(packages) != 1:
            sys.exit(f"{name}: expected one Ubuntu package, found {packages} among {sorted(hits[name])[:8]}")
        owner[name] = packages[0]
    packages = sorted(set(owner.values()))
    (work / "packages").write_text("\n".join(packages) + "\n")
    container(work, FETCH)
    source = dict(line.split("\t") for line in (work / "sources").read_text().splitlines())
    source = {p: re.sub(r" \(.*", "", s) for p, s in source.items()}
    by_source = collections.defaultdict(list)
    for p in packages:
        by_source[source[p]].append(p)
    rows = [entry(s, f"packages {', '.join(ps)}", f"https://launchpad.net/ubuntu/+source/{s}") for s, ps in sorted(by_source.items())]
    texts = [{"text": text((work / "copyright" / p).read_bytes()), "users": [source[p]]} for p in packages]
    named = {m for t in texts for m in re.findall(r"/usr/share/common-licenses/([A-Za-z0-9.-]*[A-Za-z0-9])", t["text"])}
    for path in sorted((work / "common").iterdir()):
        if path.name in named:
            texts.append({"text": text(path.read_bytes()), "users": [f"the Ubuntu packages above that name /usr/share/common-licenses/{path.name}"]})
    return owner, rows, texts


def webkit():
    version, url = pin("ci/github/webkitgtk.pin", "WEBKITGTK_VERSION"), pin("ci/github/webkitgtk.pin", "WEBKITGTK_URL")
    data = verified(url, pin("ci/github/webkitgtk.pin", "WEBKITGTK_SHA256"))
    texts = []
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:xz") as tar:
        for member in tar:
            path = member.name.split("/", 1)[-1]
            if member.isfile() and LICENSE.match(path.rsplit("/", 1)[-1]) and not WEBKIT_UNBUILT.search(path):
                texts.append({"text": text(tar.extractfile(member).read()), "users": [f"WebKitGTK's {path}"]})
    row = entry(f"WebKitGTK {version}", "LGPL-2.1-or-later, BSD-2-Clause and others", url,
                "built with ci/github/webkitgtk-build.sh and ci/github/webkitgtk-gcc12-angle.patch in this app's source code")
    return row, texts


def appimage_tools():
    """The runtime at the start of the AppImage (static, so its libraries are in it) and the start scripts."""
    version = pin("ci/github/appimage-runtime.pin", "APPIMAGE_RUNTIME_VERSION")
    parts = [
        (f"AppImage type-2 runtime {version}", "MIT", "https://github.com/AppImage/type2-runtime", [f"{GITHUB}/AppImage/type2-runtime/{version}/LICENSE"]),
        ("libfuse 3.15.0 (in the runtime)", "LGPL-2.1", "https://github.com/libfuse/libfuse/releases/tag/fuse-3.15.0",
         [f"{GITHUB}/libfuse/libfuse/fuse-3.15.0/LICENSE", f"{GITHUB}/libfuse/libfuse/fuse-3.15.0/LGPL2.txt"]),
        ("squashfuse 0.5.2 (in the runtime)", "BSD-2-Clause", "https://github.com/vasi/squashfuse/tree/0.5.2", [f"{GITHUB}/vasi/squashfuse/0.5.2/LICENSE"]),
        ("zstd (in the runtime)", "BSD-3-Clause", "https://github.com/facebook/zstd", [f"{GITHUB}/facebook/zstd/v1.5.6/LICENSE"]),
        ("zlib (in the runtime)", "Zlib", "https://github.com/madler/zlib", [f"{GITHUB}/madler/zlib/v1.3.1/LICENSE"]),
        ("mimalloc (in the runtime)", "MIT", "https://github.com/microsoft/mimalloc", [f"{GITHUB}/microsoft/mimalloc/v2.1.7/LICENSE"]),
        ("musl (in the runtime)", "MIT", "https://musl.libc.org", [f"{GITHUB}/kraj/musl/v1.2.5/COPYRIGHT"]),
        ("AppRun", "MIT", "https://github.com/AppImage/AppImageKit", [f"{GITHUB}/AppImage/AppImageKit/master/LICENSE"]),
        ("linuxdeploy-plugin-gtk (the start script)", "MIT", "https://github.com/linuxdeploy/linuxdeploy-plugin-gtk",
         [f"{GITHUB}/linuxdeploy/linuxdeploy-plugin-gtk/master/LICENSE.txt"]),
    ]
    return section(parts)


def section(parts):
    rows = [entry(name, f"{spdx}; {url}") for name, spdx, url, _ in parts]
    return rows, [{"text": text(fetch(u)), "users": [name]} for name, _, _, urls in parts for u in urls]


def gstreamer_plugin(work):
    """libgsttauriasset.so, which Tauri's bundler adds to the .deb: a Rust library built by the Tauri project."""
    url = "https://github.com/tauri-apps/tauri-gstreamer-plugin"
    at = work / "gst"
    run("git", "clone", "-q", "--depth", "1", url, at)
    # Not --locked: its lockfile names the plugin's own previous version.
    tree = run("cargo", "tree", "-e", "normal", "--target", "x86_64-unknown-linux-gnu", "--prefix", "none", "-f", "{p}", cwd=at, capture_output=True, text=True).stdout
    linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", cwd=at, capture_output=True, text=True).stdout)
    rows, texts = [], []
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if (p["name"], "v" + p["version"]) not in linked:
            continue
        name = f"{p['name']} {p['version']}"
        rows.append(entry(name, f"{p['license']}; {'https://crates.io/crates/%s/%s' % (p['name'], p['version']) if p['source'] else url}"))
        files = [f for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and LICENSE.match(f.name) and f.suffix != ".spdx"]
        if not files:
            sys.exit(f"{name}: no license file")
        texts += [{"text": text(f.read_bytes()), "users": [name]} for f in files]
    return rows, texts


def flatpak_modules(work):
    """What the Flathub shared module builds beside the app, at the commits it pins."""
    commit = pin("ci/github/flatpak-bundle.sh", "shared_modules")
    module = json.loads(fetch(f"{GITHUB}/flathub/shared-modules/{commit}/libayatana-appindicator/libayatana-appindicator-gtk3.json"))
    rows, texts = [], []
    for m in [m for m in module["modules"] if isinstance(m, dict)] + [module]:
        src = m["sources"][0]
        if src["type"] == "archive":
            files, url = [], src["url"]
            with tarfile.open(fileobj=io.BytesIO(verified(url, src["sha256"]))) as tar:
                files = [text(tar.extractfile(f).read()) for f in tar if f.isfile() and f.name.count("/") == 1 and LICENSE.match(f.name.split("/")[1])]
            name = f"{m['name']} {re.search(r'-([0-9.]+)[.]tar', url)[1]}"
        else:
            name, url = f"{m['name']} {src['tag']}", src["url"].removesuffix(".git")
            at = work / m["name"]
            run("git", "clone", "-q", src["url"], at)
            run("git", "-C", at, "-c", "advice.detachedHead=false", "checkout", "-q", src["commit"])
            files = [text(f.read_bytes()) for f in sorted(at.iterdir()) if f.is_file() and LICENSE.match(f.name)]
        if not files:
            sys.exit(f"{name}: no license file")
        rows.append(entry(name, f"LGPL-2.1, LGPL-3.0 and GPL-3.0; {url}"))
        texts += [{"text": t, "users": [name]} for t in files]
    return rows, texts


def nsis():
    script = "ci/github/tauri-nsis-tools.sh"
    version, utils = pin(script, "nsis_version"), pin(script, "utils_version")
    data = verified(f"https://github.com/tauri-apps/binary-releases/releases/download/nsis-{version}/nsis-{version}.zip", pin(script, "nsis_sha256"))
    copying = text(zipfile.ZipFile(io.BytesIO(data)).read(f"nsis-{version}/COPYING"))
    at = f"{GITHUB}/tauri-apps/nsis-tauri-utils/nsis_tauri_utils-v{utils}"
    rows, texts = section([(f"nsis_tauri_utils {utils}", "MIT OR Apache-2.0", "https://github.com/tauri-apps/nsis-tauri-utils", [f"{at}/LICENSE_MIT", f"{at}/LICENSE_APACHE-2.0"])])
    name = f"NSIS {version}"
    return [entry(name, "Zlib, bzip2-1.0.6 and CPL-1.0; https://nsis.sourceforge.io"), *rows], [{"text": copying, "users": [name]}, *texts]


def main():
    appimage, deb, out = (pathlib.Path(a).resolve() for a in sys.argv[1:])
    work = pathlib.Path(tempfile.mkdtemp())
    try:
        copy = work / "app.AppImage"
        shutil.copy(appimage, copy)
        copy.chmod(0o755)
        run(copy, "--appimage-extract", cwd=work, stdout=subprocess.DEVNULL)
        run("dpkg-deb", "-x", deb, work / "deb")
        owner, ubuntu_rows, ubuntu_texts = ubuntu(work, work / "squashfs-root")
        webkit_row, webkit_texts = webkit()
        files = {p.name for root in ("squashfs-root", "deb") for p in (work / root / "usr/lib").rglob("*") if p.is_file() or p.is_symlink()}
        known = {f: owner.get(f, "WebKitGTK" if OWN.match(f) else "tauri-gstreamer-plugin" if f == "libgsttauriasset.so" else None) for f in sorted(files - CACHES)}
        if unknown := [f for f, p in known.items() if p is None and f != "THIRD-PARTY-LICENSES.txt"]:
            sys.exit(f"no license known for {unknown}")
        tool_rows, tool_texts = appimage_tools()
        gst_rows, gst_texts = gstreamer_plugin(work)
        flatpak_rows, flatpak_texts = flatpak_modules(work)
        nsis_rows, nsis_texts = nsis()
        sections = [
            {"title": "5. Linux AppImage: WebKitGTK", "rows": [webkit_row], "texts": webkit_texts, "about": [
                "The web view the app draws in, built from the unchanged sources at the address below but for the patch named there. Libraries it carries are covered by the texts that name their directory.",
                "WebKitGTK is free software under the GNU Lesser General Public License and other licenses. You may replace it in the AppImage with your own build: extract the AppImage with --appimage-extract and run AppRun."]},
            {"title": "6. Linux AppImage: libraries from Ubuntu 22.04", "rows": ubuntu_rows, "texts": ubuntu_texts, "about": [
                "The AppImage carries these packages' files as Ubuntu built them. Each one's source code, with Ubuntu's changes, is at the address below it (apt-get source gives the same). You may replace any of them as WebKitGTK above."]},
            {"title": "7. Linux AppImage: runtime and start scripts", "rows": tool_rows, "texts": tool_texts, "about": ["What starts the AppImage and mounts its files."]},
            {"title": "8. Linux packages: Tauri's GStreamer plugin", "rows": gst_rows, "texts": gst_texts, "about": ["libgsttauriasset.so, built by the Tauri project from the plugin below and these crates."]},
            {"title": "9. Linux Flatpak: tray icon libraries", "rows": flatpak_rows, "texts": flatpak_texts, "about": [
                "Built from the sources below with the patches of https://github.com/flathub/shared-modules. WebKitGTK, GTK and the other libraries come from the GNOME runtime, which is installed separately."]},
            {"title": "10. Windows installer", "rows": nsis_rows, "texts": nsis_texts, "about": ["The installer and the uninstaller it leaves in the app's folder."]},
        ]
        out.write_text(json.dumps({"files": {k: v for k, v in known.items() if v}, "sections": sections}, indent=1))
    finally:
        shutil.rmtree(work, ignore_errors=True)


main()
