#!/usr/bin/env python3
"""A Windows installer with and without its Authenticode signature. Standard library only, on any system.

  pe-signature.py strip SIGNED               prints the SHA-256 of the unsigned file that was signed
  pe-signature.py attach UNSIGNED PEM OUT    writes the signed file from the unsigned one and its detached signature

Signing changes four things and nothing else: up to seven zero bytes bring the file's length to a multiple of eight, the
certificate table follows them, the header names the table, and the header's checksum is computed anew. `strip` refuses a file
that differs in anything else: the table must end the file and hold one certificate, that certificate must be one DER
value but for its zero padding, and the checksum must be right. The unsigned installer's header has no checksum and no table
(NSIS writes none). How many of the zero bytes are padding cannot be seen, so `strip` prints one checksum for each number that is possible,
at most eight; the files differ only in zero bytes at their end. What the certificate says, and whether Windows accepts it, is not
looked at here: the start test (rc-smoke.yml) asks Windows, and the signing and publishing workflows check the publisher.
"""
import array
import base64
import hashlib
import re
import struct
import sys
from pathlib import Path


def die(text):
    raise SystemExit(f"pe-signature: {text}")


def header(data):
    """The offsets of the checksum and of the certificate table's entry."""
    if len(data) < 0x40 or data[:2] != b"MZ":
        die("not a Windows program")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if pe + 26 > len(data) or data[pe:pe + 4] != b"PE\0\0":
        die("not a Windows program")
    optional, size = pe + 24, struct.unpack_from("<H", data, pe + 20)[0]
    directories = {0x10B: 96, 0x20B: 112}.get(struct.unpack_from("<H", data, optional)[0])
    if directories is None or size < directories + 40 or optional + size > len(data):
        die("an optional header without a certificate table entry")
    if struct.unpack_from("<I", data, optional + directories - 4)[0] < 5:
        die("an optional header without a certificate table entry")
    return optional + 64, optional + directories + 32


def checksum(data, at):
    """The PE checksum: the 16-bit words added with their carry, without the checksum itself, plus the length."""
    words = array.array("H", bytes(data) + b"\0" * (len(data) % 2))
    if sys.byteorder == "big":
        words.byteswap()
    total = sum(words) - sum(struct.unpack_from("<HH", data, at))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return (total + len(data)) & 0xFFFFFFFF


def der_length(blob):
    """The length of the one DER SEQUENCE that `blob` starts with."""
    if len(blob) < 2 or blob[0] != 0x30:
        die("the signature is not PKCS #7")
    if blob[1] < 0x80:
        return 2 + blob[1]
    n = blob[1] & 0x7F
    if not 1 <= n <= 4 or len(blob) < 2 + n:
        die("the signature is not PKCS #7")
    return 2 + n + int.from_bytes(blob[2:2 + n], "big")


def strip(data):
    checksum_at, entry = header(data)
    table, size = struct.unpack_from("<II", data, entry)
    if not table and not size:
        die("the file carries no signature")
    if table % 8 or table < entry + 8 or size < 16 or table + size != len(data):
        die("the certificate table does not end the file")
    length, revision, kind = struct.unpack_from("<IHH", data, table)
    if revision != 0x200 or kind != 2 or length <= 8 or (length + 7) & ~7 != size:
        die("the certificate table holds something else than one Authenticode signature")
    blob = data[table + 8:]
    end = der_length(blob)
    if end > length - 8 or len(blob) - end >= 8 or any(blob[end:]):
        die("something follows the signature in the certificate table")
    if struct.unpack_from("<I", data, checksum_at)[0] != checksum(data, checksum_at):
        die("the header's checksum is wrong")
    body = bytearray(data[:table])
    struct.pack_into("<I", body, checksum_at, 0)
    struct.pack_into("<II", body, entry, 0, 0)
    padding = 0
    while padding < 7 and body[table - padding - 1] == 0:
        padding += 1
    digest = hashlib.sha256(body[:table - padding])
    found = [digest.hexdigest()]
    for _ in range(padding):
        digest.update(b"\0")
        found.append(digest.hexdigest())
    return found


def attach(data, pem):
    m = re.fullmatch(r"\s*-----BEGIN PKCS7-----\s+([A-Za-z0-9+/=\s]+)-----END PKCS7-----\s*", pem)
    if not m:
        die("the detached signature is not one PKCS7 block")
    blob = base64.b64decode("".join(m[1].split()), validate=True)
    if der_length(blob) != len(blob):
        die("something follows the detached signature")
    checksum_at, entry = header(data)
    if struct.unpack_from("<II", data, entry) != (0, 0):
        die("the file carries a signature already")
    out = bytearray(data) + b"\0" * (-len(data) % 8)
    blob += b"\0" * (-len(blob) % 8)
    struct.pack_into("<II", out, entry, len(out), 8 + len(blob))
    out += struct.pack("<IHH", 8 + len(blob), 0x200, 2) + blob
    struct.pack_into("<I", out, checksum_at, checksum(out, checksum_at))
    return out


def main(args):
    if len(args) == 2 and args[0] == "strip":
        sys.stdout.buffer.write("".join(f"{h}\n" for h in strip(Path(args[1]).read_bytes())).encode())
    elif len(args) == 4 and args[0] == "attach":
        signed = attach(Path(args[1]).read_bytes(), Path(args[2]).read_text(encoding="ascii"))
        with open(args[3], "xb") as f:
            f.write(signed)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
