#!/usr/bin/env python3
"""Tests for ci/github/android-registrar-check.py using stub aapt2 and dexdump binaries."""

import os
import pathlib
import stat
import subprocess
import sys
import tempfile
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "android-registrar-check.py"

NORMAL_MANIFEST = """\
N: android=http://schemas.android.com/apk/res/android (line=2)
  E: manifest (line=2)
    E: application (line=10)
      E: service (line=20)
        A: http://schemas.android.com/apk/res/android:name(0x01010003)="com.google.mlkit.common.internal.MlKitComponentDiscoveryService" (Raw: "com.google.mlkit.common.internal.MlKitComponentDiscoveryService")
        E: meta-data (line=25)
          A: http://schemas.android.com/apk/res/android:name(0x01010003)="com.google.firebase.components:com.google.mlkit.common.internal.CommonComponentRegistrar" (Raw: "com.google.firebase.components:com.google.mlkit.common.internal.CommonComponentRegistrar")
          A: http://schemas.android.com/apk/res/android:value(0x01010024)="com.google.firebase.components.ComponentRegistrar" (Raw: "com.google.firebase.components.ComponentRegistrar")
"""

NO_RESID_MANIFEST = NORMAL_MANIFEST.replace("(0x01010003)", "").replace("(0x01010024)", "")

NO_DISCOVERY_MANIFEST = """\
N: android=http://schemas.android.com/apk/res/android (line=2)
  E: manifest (line=2)
    E: application (line=10)
      E: activity (line=15)
        A: http://schemas.android.com/apk/res/android:name(0x01010003)="org.dash.wallet.mobile.MainActivity"
"""

DEX_WITH_INIT = """\
Class #0            -
  Class descriptor  : 'Lcom/google/mlkit/common/internal/CommonComponentRegistrar;'
  Direct methods    -
    #0              : (in Lcom/google/mlkit/common/internal/CommonComponentRegistrar;)
      name          : '<init>'
      type          : '()V'
"""

DEX_WITHOUT_INIT = """\
Class #0            -
  Class descriptor  : 'Lcom/google/mlkit/common/internal/CommonComponentRegistrar;'
  Direct methods    -
    #0              : (in Lcom/google/mlkit/common/internal/CommonComponentRegistrar;)
      name          : 'getComponents'
      type          : '()Ljava/util/List;'
"""


def write_stub(path: pathlib.Path, body: str) -> None:
    path.write_text(f"#!/usr/bin/env bash\n{body}\n", encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


def run_case(tmp: pathlib.Path, manifest_out: str, dex_out: str) -> subprocess.CompletedProcess:
    tools = tmp / "tools"
    tools.mkdir(exist_ok=True)
    (tmp / "manifest.txt").write_text(manifest_out, encoding="utf-8")
    (tmp / "dex.txt").write_text(dex_out, encoding="utf-8")
    write_stub(tools / "aapt2", f'cat "{tmp / "manifest.txt"}"')
    write_stub(tools / "dexdump", f'cat "{tmp / "dex.txt"}"')
    apk = tmp / "app.apk"
    with zipfile.ZipFile(apk, "w") as z:
        z.writestr("classes.dex", b"stub")
    env = {**os.environ, "ANDROID_BUILD_TOOLS": str(tools)}
    return subprocess.run([sys.executable, "-I", str(SCRIPT), str(apk)], env=env, capture_output=True, text=True)


def main() -> int:
    failures = 0

    def check(name: str, ok: bool, detail: str = "") -> None:
        nonlocal failures
        if ok:
            print(f"ok   {name}")
        else:
            print(f"FAIL {name}: {detail}", file=sys.stderr)
            failures += 1

    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)

        r = run_case(tmp, NORMAL_MANIFEST, DEX_WITH_INIT)
        check("kept registrar passes", r.returncode == 0 and "1 registrar(s) named" in r.stdout, r.stderr + r.stdout)

        r = run_case(tmp, NORMAL_MANIFEST, DEX_WITHOUT_INIT)
        check("registrar without <init>() fails", r.returncode != 0 and "no <init>()" in r.stderr, r.stderr + r.stdout)

        r = run_case(tmp, NO_RESID_MANIFEST, DEX_WITHOUT_INIT)
        check(
            "aapt2 format drift with ComponentDiscoveryService fails closed",
            r.returncode != 0 and "0 registrars were parsed" in r.stderr,
            r.stderr + r.stdout,
        )

        r = run_case(tmp, NO_DISCOVERY_MANIFEST, DEX_WITH_INIT)
        check("APK without ComponentDiscoveryService passes with 0 registrars", r.returncode == 0 and "0 registrar(s) named" in r.stdout, r.stderr + r.stdout)

    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
