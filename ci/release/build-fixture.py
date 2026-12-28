#!/usr/bin/env python3
"""The files of a small build and of its release, for the tests: what release.yml, the signing and the publishing leave.

  build-fixture.py DIR X.Y.Z [LENGTH [GNUPGHOME]]

  DIR/unsigned/   the artifact unsigned-signing-inputs-vX.Y.Z      DIR/macos/  macos-signed-vX.Y.Z
  DIR/dist-linux/ and DIR/dist-windows/                            DIR/signed/ stable-signed-vX.Y.Z
  DIR/release/    the files that SHA256SUMS lists, SHA256SUMS and SHA256SUMS.asc    DIR/manifest  stable-update.json

The Windows installer is a real, tiny PE file of LENGTH bytes (default 1021, so the signature needs padding), and is signed
with a PKCS #7 block that nobody would trust. SHA256SUMS is signed with the key in GNUPGHOME, or its signature is none.
"""
import base64
import hashlib
import importlib.util
import io
import pathlib
import struct
import subprocess
import sys
import tarfile

sys.dont_write_bytecode = True  # ship.sh refuses a ci/release with anything new in it
here = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("pe_signature", here / "pe-signature.py")
pe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pe)


def installer(version, length):
    data = bytearray(length)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, 0x80)
    data[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HH", data, 0x84, 0x14C, 1)
    struct.pack_into("<H", data, 0x94, 0xE0)
    struct.pack_into("<H", data, 0x98, 0x10B)
    struct.pack_into("<I", data, 0x98 + 92, 16)
    text = f"installer of {version}".encode()
    data[0x200:0x200 + len(text)] = text
    data[-1] = 0x55
    return bytes(data)


def pack(path, files):
    with tarfile.open(path, "w") as tar:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))


def main(out, version, length="1021", gnupg=None):
    out, prefix = pathlib.Path(out), f"dashpay-desktop-{version}-"
    for d in ("unsigned", "macos", "dist-linux", "dist-windows", "signed", "release"):
        (out / d).mkdir(parents=True)
    files = {prefix + n: f"{version} {n}\n".encode() for n in (
        "linux-amd64.deb", "linux-x86_64.AppImage", "linux-x86_64.flatpak", "sbom-npm.cdx.json", "sbom-rust.cdx.json")}
    exe = prefix + "windows-x64-setup.exe"
    dmg, app = prefix + "macos-universal.dmg", prefix + "macos-universal.app.tar.gz"
    unsigned = installer(version, int(length))
    signature = b"\x30\x82\x01\x01" + hashlib.sha256(version.encode()).digest() * 8 + b"\x01"
    pem = "-----BEGIN PKCS7-----\n" + base64.encodebytes(signature).decode() + "-----END PKCS7-----\n"
    lines = {n: hashlib.sha256(d).hexdigest() for n, d in {**files, exe: unsigned, dmg: b"unsigned\n", prefix + "macos-unsigned.tar.gz": b"unsigned\n"}.items()}
    (out / "unsigned/unsigned.SHA256SUMS").write_text("".join(f"{h}  {n}\n" for n, h in sorted(lines.items())))
    mac = {dmg: f"{version} dmg\n".encode(), app: f"{version} app\n".encode()}
    pack(out / "macos" / (prefix + "macos-ci-signed.tar"), {"dist/" + dmg: mac[dmg], "feed/" + app: mac[app], "osx/DashPay Desktop.app/manifest.json": b"{}"})
    for n in ("linux-amd64.deb", "linux-x86_64.AppImage"):
        (out / "dist-linux" / (prefix + n)).write_bytes(files[prefix + n])
    (out / "dist-windows" / exe).write_bytes(unsigned)
    files.update(mac)
    files[exe] = bytes(pe.attach(unsigned, pem))
    for n, d in files.items():
        (out / "release" / n).write_bytes(d)
    sums = "".join(f"{hashlib.sha256(d).hexdigest()}  {n}\n" for n, d in sorted(files.items())).encode()
    (out / "release/SHA256SUMS").write_bytes(sums)
    signed_sums = b"signature\n" if not gnupg else subprocess.run(
        ["gpg", "--homedir", gnupg, "--batch", "--quiet", "--armor", "--detach-sign"], input=sums, stdout=subprocess.PIPE, check=True).stdout
    (out / "release/SHA256SUMS.asc").write_bytes(signed_sums)
    manifest = f'{{"version": "{version}"}}\n'.encode()
    (out / "manifest").write_bytes(manifest)
    (out / "signed" / dmg).write_bytes(mac[dmg])
    pack(out / "signed/signatures.tar", {"sigs/SHA256SUMS": sums, "sigs/SHA256SUMS.asc": signed_sums, "sigs/win/" + exe + ".pem": pem.encode(),
                                         "sigs/stable/stable-update.json": manifest, "sigs/stable/stable-update.json.asc": b"signature\n"})


main(*sys.argv[1:])
