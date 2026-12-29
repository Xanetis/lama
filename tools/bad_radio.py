# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Xanetis
"""A radio station with all the troubles of real ones, on this computer.

    python tools/bad_radio.py MP3_FILE [PORT]

Sends the file in real time, over and over, with ICY titles that change
every 5 seconds. Addresses (http://127.0.0.1:PORT/...):
  /ok        plays on
  /cut       closes the connection after 6 s (each time)
  /silent    stops sending after 6 s, the connection stays open
  /down      6 s, then the station is off for 8 s, then plays again
  /old       titles in Windows-1250 instead of UTF-8
  /slow      sends at 80 % of the speed needed
  /mute      accepts the connection and never answers
  /404  /html  /loop (redirects to itself)  /moved (redirects to /ok)
  /list.pls  /list.m3u (playlists that point at /ok)
"""

import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

RATE = 128_000 // 8
METAINT = 16_000
down_until = 0.0


class Station(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *a):
        print(time.strftime("%H:%M:%S"), self.path, *a[1:], flush=True)

    def plain(self, code, kind, body, **headers):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        for k, v in headers.items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body.encode())

    def do_GET(self):
        global down_until
        base = f"http://{self.headers['Host']}"
        p = self.path
        if p == "/mute":
            time.sleep(120)
        elif p == "/404":
            self.plain(404, "text/plain", "no such station")
        elif p == "/html":
            self.plain(200, "text/html", "<html><body>Our radio!</body></html>" * 50)
        elif p in ("/loop", "/moved"):
            self.plain(302, "text/plain", "", Location=base + ("/ok" if p == "/moved" else p))
        elif p == "/list.pls":
            self.plain(200, "audio/x-scpls", f"[playlist]\nNumberOfEntries=1\nFile1={base}/ok\nTitle1=Test\n")
        elif p == "/list.m3u":
            self.plain(200, "audio/x-mpegurl", f"#EXTM3U\n#EXTINF:-1,Test\n{base}/ok\n")
        elif p == "/down" and time.time() < down_until:
            self.plain(503, "text/plain", "off air")
        else:
            self.play(p)

    def play(self, path):
        global down_until
        icy = self.headers.get("Icy-MetaData") == "1"
        self.send_response(200)
        self.send_header("Content-Type", "audio/mpeg")
        self.send_header("icy-name", "Bad Radio")
        if icy:
            self.send_header("icy-metaint", str(METAINT))
        self.end_headers()
        speed = 0.8 if path == "/slow" else 1.0
        start, sent, until_meta, said = time.time(), 0, METAINT, None
        # As real stations do: a few seconds at once, then in real time.
        ahead = 3 * RATE
        try:
            while True:
                t = time.time() - start
                if t > 6 and path in ("/cut", "/down"):
                    if path == "/down":
                        down_until = time.time() + 8
                    return
                if t > 6 and path == "/silent":
                    time.sleep(120)
                    return
                due = int(ahead + t * RATE * speed)
                while sent < due:
                    n = min(until_meta, 2048)
                    pos = sent % len(MUSIC)
                    piece = MUSIC[pos:pos + n]
                    self.wfile.write(piece)
                    sent += len(piece)
                    until_meta -= len(piece)
                    if until_meta == 0:
                        until_meta = METAINT
                        if icy:
                            title = f"Zażółć gęślą - Song {int(t // 5) + 1}"
                            text = b"" if title == said else f"StreamTitle='{title}';".encode(
                                "cp1250" if path == "/old" else "utf-8")
                            said = title
                            blocks = -(-len(text) // 16)
                            self.wfile.write(bytes([blocks]) + text.ljust(blocks * 16, b"\0"))
                time.sleep(0.05)
        except OSError:
            pass


MUSIC = Path(sys.argv[1]).read_bytes()
ThreadingHTTPServer.daemon_threads = True
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2]) if len(sys.argv) > 2 else 8765), Station).serve_forever()
