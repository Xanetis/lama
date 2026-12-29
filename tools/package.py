# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Xanetis
"""Builds the portable package: dist/Lama-<version>/ and the same as a .zip.

    python tools/package.py

Builds the release version, collects what must go with it and checks that
the program needs nothing that a freshly installed Windows does not have.
"""

import hashlib
import json
import re
import shutil
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Apart from everyday builds, which keep the paths for the debugger.
TARGET = ROOT / "target" / "package"
BUILT = TARGET / "release"
DIST = ROOT / "dist"
FFMPEG = ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll", "swresample-6.dll"]
SYSTEM32 = Path("C:/Windows/System32")
# In System32 only after something else has installed them.
NOT_WINDOWS = re.compile(r"(vcruntime|msvcp|concrt|vcomp|mfc)\d+.*\.dll", re.I)


def imports(path):
    """DLLs the file needs, those loaded on first use included."""
    d = path.read_bytes()
    pe = struct.unpack_from("<I", d, 0x3C)[0]
    count, opt_size = struct.unpack_from("<H12xH", d, pe + 6)
    opt = pe + 24
    sections = [
        struct.unpack_from("<IIII", d, opt + opt_size + 40 * i + 8) for i in range(count)
    ]

    def at(rva):
        for size, start, raw_size, raw in sections:
            if start <= rva < start + max(size, raw_size):
                return rva - start + raw
        raise ValueError(f"{path.name}: bad address")

    found = []
    # Data directory, size of its entries, where the name is in an entry.
    for directory, entry, name in ((1, 20, 12), (13, 32, 4)):
        table = struct.unpack_from("<I", d, opt + 112 + 8 * directory)[0]
        pos = at(table) if table else None
        while pos is not None and (rva := struct.unpack_from("<I", d, pos + name)[0]):
            start = at(rva)
            found.append(d[start:d.index(b"\0", start)].decode())
            pos += entry
    return found


def check(folder):
    shipped = {f.name.lower() for f in folder.iterdir()}
    for f in [folder / "lama.exe"] + [folder / n for n in FFMPEG]:
        for dll in imports(f):
            low = dll.lower()
            if low in shipped or low.startswith("api-ms-win-"):
                continue
            if NOT_WINDOWS.fullmatch(low) or not (SYSTEM32 / low).exists():
                sys.exit(f"{f.name} needs {dll}, which is not a part of Windows")


def build():
    """The release version, without the paths of this computer in lama.exe."""
    # The last prefix that fits wins; the linker writes the path of the .pdb.
    flags = [f"--remap-path-prefix={Path.home()}=home", f"--remap-path-prefix={ROOT}=lama",
             "-Clink-arg=/PDBALTPATH:%_PDB%"]
    subprocess.run(["cargo", "build", "--release", "--locked", "--target-dir", TARGET, "--config",
                    f"target.x86_64-pc-windows-msvc.rustflags={json.dumps(flags)}"],
                   cwd=ROOT, check=True)


def check_paths(folder):
    """Nothing in the package may say whose computer it was made on."""
    private = {str(p) for p in (ROOT, Path.home())}
    private |= {p.replace("\\", "/") for p in private} | {Path.home().name}
    for f in (f for f in folder.rglob("*") if f.is_file()):
        data = f.read_bytes().lower()
        for p in private:
            if p.lower().encode() in data or p.lower().encode("utf-16-le") in data:
                sys.exit(f"{f.name} contains {p}")


def main():
    build()
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    version = re.search(r'^version = "(.+?)"', manifest, re.M)[1]
    name = f"Lama-{version}"
    folder = DIST / name
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)

    for f in ["lama.exe"] + FFMPEG:
        shutil.copy2(BUILT / f, folder / f)
    for f in ["LICENSE", "NOTICE"]:
        shutil.copy2(ROOT / f, folder / f)
    shutil.copytree(ROOT / "licenses", folder / "licenses")
    # For Notepad on any Windows 10: a byte order mark and CRLF.
    text = (ROOT / "package" / "README.txt").read_text(encoding="utf-8")
    (folder / "README.txt").write_text(text, encoding="utf-8-sig", newline="\r\n")
    check(folder)
    check_paths(folder)

    archive = DIST / f"{name}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(folder.rglob("*")):
            z.write(f, f.relative_to(DIST))
    with zipfile.ZipFile(archive) as z:
        if bad := z.testzip():
            sys.exit(f"{archive.name}: {bad} is damaged")
    size = sum(f.stat().st_size for f in folder.rglob("*") if f.is_file())
    print(f"{folder}  {size / 2**20:.0f} MB")
    print(f"{archive}  {archive.stat().st_size / 2**20:.0f} MB")
    print(f"SHA-256 {hashlib.sha256(archive.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()
