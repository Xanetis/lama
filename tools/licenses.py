# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Xanetis
"""Collects the licenses of everything Lama ships with (SPEC section 14).

Writes, in licenses/:
  components.txt        names, versions and licenses; shown under "About"
  THIRD-PARTY.txt       the license texts of the Rust packages
  Rust-library.html     copyrights of the Rust standard library
  FFmpeg/README.txt     which build it is, its source and how to replace it
  FFmpeg/LGPL-3.0.txt   copied from the FFmpeg package

FFmpeg/libraries.txt, for what is built into FFmpeg, is made by
ffmpeg_licenses.py.

Run it after changing dependencies, Rust or FFmpeg. Everything comes from
this disk (Cargo's package cache, the Rust toolchain, third_party/,
tools/license-texts/):

    python tools/licenses.py
"""

import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "licenses"
TARGET = "x86_64-pc-windows-msvc"
# Texts that their packages come without, copied from where they are published.
TEXTS = ROOT / "tools" / "license-texts"
LICENSE_FILES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")

# LICENSE.chromium of AccessKit, whose packages come without it.
CHROMIUM = """Parts of AccessKit are derived from Chromium:

Copyright 2015 The Chromium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


def run(*args):
    out = subprocess.run(args, cwd=ROOT, capture_output=True, check=True)
    return out.stdout.decode("utf-8")


def read(path):
    text = Path(path).read_text(encoding="utf-8-sig", errors="replace")
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text.rstrip("\n") + "\n", encoding="utf-8", newline="\n")
    print(f"{path.relative_to(ROOT)}: {path.stat().st_size // 1024} KB")


def shipped_packages():
    """Packages compiled into lama.exe: no build tools, no dev-dependencies."""
    meta = json.loads(
        run("cargo", "metadata", "--format-version", "1", "--locked",
            "--filter-platform", TARGET)
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, todo = {root}, [root]
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            if normal and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    seen.remove(root)
    return sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"]))


def license_texts(package):
    folder = Path(package["manifest_path"]).parent
    files = [
        f for f in sorted(folder.iterdir())
        if f.is_file() and f.name.upper().startswith(LICENSE_FILES)
        # Of "Apache-2.0 OR GPL-2.0-only" Lama uses the former.
        and "GPL" not in f.name.upper()
    ]
    return [read(f) for f in files]


def third_party(packages):
    """Every different text once, under the packages it belongs to."""
    apache = read(ROOT / "LICENSE")
    boost = next(
        t for p in packages if p["license"] == "BSL-1.0" for t in license_texts(p)
    )
    wtfpl = next(
        t for p in packages if p["license"] == "WTFPL" for t in license_texts(p)
    )
    users = {}
    for p in packages:
        texts = license_texts(p)
        if not texts:
            # Published without the text: the standard one of a license the
            # package offers.
            if "Apache-2.0" in p["license"]:
                texts = [apache]
            elif p["license"] == "BSL-1.0":
                texts = [boost]
            elif p["license"] == "WTFPL":
                texts = [wtfpl]
            elif p["name"].startswith("webview2-com"):
                texts = [read(TEXTS / "webview2-com.txt")]
            else:
                sys.exit(f"no license text for {p['name']} ({p['license']})")
        if p["name"].startswith("accesskit"):
            texts = texts + [CHROMIUM]
        if p["name"] == "webview2-com-sys":
            # It carries Microsoft's WebView2 loader, which ends up in lama.exe.
            texts = texts + [read(TEXTS / "webview2-sdk.txt")]
        for t in texts:
            # Copies often differ only in line breaks.
            users.setdefault(" ".join(t.split()), (t, []))[1].append(
                f"{p['name']} {p['version']}"
            )
    line = "=" * 78
    parts = [
        "Licenses of the Rust packages built into Lama.\n"
        "Made by tools/licenses.py; the list of packages is in components.txt."
    ]
    for text, names in users.values():
        parts.append(f"{line}\n{', '.join(names)}\n{line}\n\n{text}")
    return "\n\n\n".join(parts)


def ffmpeg_readme(folder):
    version = run(str(folder / "bin" / "ffmpeg.exe"), "-hide_banner", "-version")
    lines = version.splitlines()
    name = lines[0].split()[2]
    commit = name.split("-g")[1].split("-")[0]
    config = next(l for l in lines if l.startswith("configuration:")).split()[1:]
    if "--enable-gpl" in config or "--enable-nonfree" in config:
        sys.exit("this FFmpeg build is not an LGPL one")
    options = "\n".join(f"  {o}" for o in config)
    return f"""FFmpeg in Lama
==============

Lama plays music with the FFmpeg libraries (https://ffmpeg.org), Copyright
the FFmpeg developers, licensed under the GNU Lesser General Public License,
version 3 or later: LGPL-3.0.txt, which supplements the GNU General Public
License in GPL-3.0.txt.

The libraries are the separate files next to lama.exe:
  avcodec-62.dll, avformat-62.dll, avutil-60.dll, swresample-6.dll

They are unmodified files of an LGPL build by BtbN:
  version:        {name}
  package:        {folder.name}.zip
  from:           https://github.com/BtbN/FFmpeg-Builds/releases

Source code
-----------
  FFmpeg:         https://github.com/FFmpeg/FFmpeg/tree/{commit}
  build scripts, which name the sources of the libraries built in:
                  https://github.com/BtbN/FFmpeg-Builds
  Copies of both are attached to the releases of Lama:
                  https://github.com/Xanetis/lama/releases

Using your own build
--------------------
Close Lama and replace the DLLs with those of any shared FFmpeg 8.1 build
with the same file names. Lama does not check where they come from. You may
also reverse engineer Lama to debug such changes.

Configuration of this build
---------------------------
The options "--enable-lib..." name the other libraries built in, each under
its own license: the full texts are in libraries.txt.

{options}
"""


def main():
    packages = shipped_packages()
    rows = [f"{p['name']} {p['version']}: {p['license'].replace('/', ' OR ')}"
            for p in packages]
    write(OUT / "components.txt", "\n".join(rows))
    write(OUT / "THIRD-PARTY.txt", third_party(packages))

    sysroot = Path(run("rustc", "--print", "sysroot").strip())
    write(OUT / "Rust-library.html",
          read(sysroot / "share/doc/rust/COPYRIGHT-library.html"))

    ffmpeg = next((ROOT / "third_party").glob("ffmpeg-*-lgpl-shared-*"))
    write(OUT / "FFmpeg/README.txt", ffmpeg_readme(ffmpeg))
    write(OUT / "FFmpeg/LGPL-3.0.txt", read(ffmpeg / "LICENSE.txt"))
    if not (OUT / "FFmpeg/GPL-3.0.txt").exists():
        sys.exit("licenses/FFmpeg/GPL-3.0.txt is missing (keep it in git)")
    libraries = OUT / "FFmpeg/libraries.txt"
    if not libraries.exists() or libraries.stat().st_mtime < ffmpeg.stat().st_mtime:
        print("FFmpeg has changed? then run tools/ffmpeg_licenses.py too")


if __name__ == "__main__":
    os.environ.setdefault("PYTHONUTF8", "1")
    main()
