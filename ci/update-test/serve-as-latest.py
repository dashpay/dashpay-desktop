#!/usr/bin/env python3
"""The files of one version as github.com's Latest release, on this machine only (start.sh).

  serve-as-latest.py REPO DIR vX.Y.Z CERT KEY LOG [PORT]

It answers the addresses that an installed copy asks for an update, with the files in DIR, and nothing else. KEY is deleted as
soon as it is loaded, before the first answer. While a file LOG.slow exists, a big file trickles, so that a test can end the app
in the middle of the download.
"""
import http.server
import os
import pathlib
import re
import shutil
import ssl
import sys
import time

repo, files, tag, cert, key, log, *port = sys.argv[1:]
address = re.compile(rf"/{re.escape(repo)}/releases/(?:latest/download|download/{re.escape(tag)})/([A-Za-z0-9_-][A-Za-z0-9._-]*)")


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        m = address.fullmatch(self.path.split("?")[0])
        path = pathlib.Path(files) / m[1] if m else None
        found = path is not None and path.is_file() and not path.is_symlink()
        self.send_response(200 if found else 404)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(path.stat().st_size if found else 0))
        self.end_headers()
        if found:
            with path.open("rb") as f:
                while os.path.exists(log + ".slow") and (part := f.read(1 << 18)):
                    self.wfile.write(part)
                    time.sleep(0.25)
                shutil.copyfileobj(f, self.wfile)

    def log_message(self, fmt, *args):
        agent = self.headers.get("User-Agent") if getattr(self, "headers", None) else "-"
        with open(log, "a", encoding="utf-8") as f:
            f.write(f"{self.log_date_time_string()} {agent} {fmt % args}\n")


server = http.server.ThreadingHTTPServer(("127.0.0.1", int(port[0]) if port else 443), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
os.unlink(key)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
