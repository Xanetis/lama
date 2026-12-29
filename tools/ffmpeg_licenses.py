# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Xanetis
"""Collects the licenses of the libraries built into the FFmpeg DLLs.

    python tools/ffmpeg_licenses.py [WORK_FOLDER]

Writes licenses/FFmpeg/libraries.txt. Unlike licenses.py it needs the network:
the FFmpeg package names its libraries but comes without their licenses, so
the texts are read from the repository of each, in the very version the build
used (BtbN's scripts of that day). Run it after changing FFmpeg. Nothing that
it fetches is run.
"""

import json
import re
import subprocess
import sys
import tempfile
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "licenses" / "FFmpeg" / "libraries.txt"
BUILDS = "https://github.com/BtbN/FFmpeg-Builds.git"
# What the scripts leave out of the win64 LGPL build of FFmpeg 8.1, and what
# only such parts need.
LEFT_OUT = re.compile(
    r"10-xorg|x11/|pulseaudio|avisynth|davs2|50-dvd/|fdk-aac|frei0r|libcurl/|"
    r"rubberband|fftw3|libpciaccess|libdrm|vidstab|whisper|x264|x265|xavs2|xvid|zvbi")
LICENSE = re.compile(
    r"(^|/)LICENSES/[^/]+$|(^|/)(FTL\.TXT|(UN)?LICEN[SC]E[^/]*|COPYING[^/]*|"
    r"COPYRIGHT[^/]*|NOTICE[^/]*|PATENTS[^/]*)$", re.I)
CODE = re.compile(r"\.(c|h|cc|cpp|hpp|py|sh|rs|js|cmake|in|html|png|yml|yaml|json|am|build)$", re.I)
# Never a part of the library itself.
BESIDE = re.compile(
    r"(^|/)(\.\w+|tests?|testing|testdata|examples?|fuzz\w*|bench\w*|demos?|java|python|"
    r"android|ios|swift|www|website|ci|packaging|installer|googletest|gtest|gradle|mingw-w64-tools|modules|"
    r"cairo-trace|perf)/|greatest", re.I)
# Code inside a library that its repository only points at.
POINTED_AT = re.compile(r"test|jinja|markupsafe|corpus|gyp|krb5|wycheproof|boringssl|"
                        r"pyca|oqs|gost|fuzz|tlsfuzzer|cloudflare|libpng|zlib|depot|sjpeg|ci-templates|gi-docgen|/gir|"
                        r"python|tlslite|ecdsa|pkcs11|abi-|benchmark|dlg", re.I)


def git(folder, *args):
    out = subprocess.run(["git", "-C", str(folder), *args], capture_output=True, timeout=240)
    if out.returncode:
        raise RuntimeError(out.stderr.decode("utf-8", "replace").strip()[-300:])
    return out.stdout


def fetch(work, name, url, commit):
    """The tree of one version, without its history and mostly without files."""
    folder = work / re.sub(r"\W+", "-", name)
    if not (folder / "ok").exists():
        folder.mkdir(parents=True, exist_ok=True)
        git(folder, "init", "-q")
        for key, value in (("url", url), ("promisor", "true"), ("partialclonefilter", "blob:none")):
            git(folder, "config", f"remote.origin.{key}", value)
        git(folder, "fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", commit)
        git(folder, "update-ref", "refs/heads/it", "FETCH_HEAD^{commit}")
        (folder / "ok").touch()
    return folder


def texts_of(work, name, url, commit, depth=0):
    """[(library, file, text)] of a repository and of those it points at."""
    folder = fetch(work, name, url, commit)
    found, modules = [], {}
    for line in git(folder, "ls-tree", "-r", "it").decode("utf-8", "replace").splitlines():
        (mode, _, sha), path = line.split("\t")[0].split(), line.split("\t")[1]
        if mode == "120000":  # only leads to another file
            continue
        if mode == "160000":
            modules[path] = sha
        elif LICENSE.search(path) and not CODE.search(path) and not BESIDE.search(path):
            text = git(folder, "cat-file", "blob", sha).decode("utf-8", "replace")
            found.append((name, path, text))
    if "nv-codec-headers" in url:
        text = git(folder, "show", "it:include/ffnvcodec/nvEncodeAPI.h").decode()
        found.append((name, "nvEncodeAPI.h", text[2:text.index("*/")]))
    more = []
    if modules and depth < 2:
        spec = git(folder, "show", "it:.gitmodules").decode()
        for part in spec.split("[submodule")[1:]:
            path = re.search(r"path\s*=\s*(\S+)", part)[1]
            link = re.search(r"url\s*=\s*(\S+)", part)[1]
            if link.startswith(".."):
                base = url.removesuffix(".git").split("/")
                while link.startswith("../"):
                    link, base = link[3:], base[:-1]
                link = "/".join(base + [link])
            if path in modules and not POINTED_AT.search(path):
                more.append((f"{name}: {path.split('/')[-1]}", link, modules[path]))
    if name == "shaderc":
        deps = git(folder, "show", "it:DEPS").decode()
        for part, link in (("glslang", "https://github.com/KhronosGroup/glslang.git"),
                           ("spirv_tools", "https://github.com/KhronosGroup/SPIRV-Tools.git")):
            sha = re.search(rf"'{part}_revision': '(\w+)'", deps)[1]
            more.append((f"shaderc: {part}", link, sha))
    for m in more:
        found += texts_of(work, *m, depth + 1)
    if not found:
        raise RuntimeError(f"no license file in {name}")
    return found


def from_web(name, url, file):
    request = urllib.request.Request(url, headers={"User-Agent": "Lama"})
    with urllib.request.urlopen(request, timeout=60) as r:
        return (name, file, r.read().decode("utf-8", "replace"))


def crates(work, name, package):
    """The Rust packages compiled into a library written in Rust."""
    folder = work / name
    git(folder, "checkout", "-q", "-f", "it")
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform",
         "x86_64-pc-windows-gnu"], cwd=folder, capture_output=True, check=True).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(i for i, p in packages.items() if p["name"] == package)
    seen, todo = {root}, [root]
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]) and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    found = []
    for p in (packages[i] for i in seen):
        if p["source"] is None:
            continue
        here = Path(p["manifest_path"]).parent
        label = f"{name}: {p['name']} {p['version']}"
        files = [f for f in here.iterdir() if f.is_file() and LICENSE.search(f.name)
                 and not CODE.search(f.name)]
        for f in files:
            found.append((label, f.name, f.read_text("utf-8", "replace")))
        if not files:
            found.append((label, "", f"Published without a license text, as: {p['license']}."
                          f"\nAuthors: {', '.join(p['authors']) or 'not named'}\n{p['repository'] or ''}"))
    return found


def main():
    work = Path(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp()).resolve()
    readme = (OUT.parent / "README.txt").read_text("utf-8")
    d = re.search(r"--extra-version=(\d{4})(\d\d)(\d\d)", readme)
    builds = work / "builds"
    if not builds.exists():
        git(work, "clone", "-q", "--filter=blob:none", BUILDS, str(builds))
    day = git(builds, "rev-list", "-1", f"--before={d[1]}-{d[2]}-{d[3]} 14:00", "origin/HEAD").decode().strip()
    git(builds, "checkout", "-q", day)

    jobs, web = {}, []
    for script in sorted((builds / "scripts.d").rglob("*.sh")):
        path = script.relative_to(builds / "scripts.d").as_posix()
        if LEFT_OUT.search(path):
            continue
        values = dict(re.findall(r'^SCRIPT_(\w+?)="([^"]*)"', script.read_text("utf-8"), re.M))
        name = re.sub(r"^\d+-", "", script.stem)
        for n in ("", "2", "3"):
            url = values.get(f"REPO{n}")
            if url and (commit := values.get(f"COMMIT{n}")):
                label = name if not n else url.split("/")[-1].removesuffix(".git") + ("" if n == "2" else " (other)")
                jobs[label] = (url, commit)
            elif url and "lame" in url:
                web += [(name, f"{url}/{f}?p={values['REV']}", f) for f in ("COPYING", "LICENSE")]
    gcc = "https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-15.2.0/"
    web += [("GCC runtime (libgcc, libstdc++, libgomp)", gcc + f, f)
            for f in ("COPYING.RUNTIME", "COPYING3")]

    found, failed = [], []
    with ThreadPoolExecutor(12) as pool:
        waiting = {n: pool.submit(texts_of, work, n, *j) for n, j in jobs.items()}
        waiting |= {f"{w[0]} {w[2]}": pool.submit(lambda w: [from_web(*w)], w) for w in web}
        for name, result in waiting.items():
            try:
                found += result.result()
            except Exception as e:  # noqa: BLE001, all of them are listed
                failed.append(f"{name}: {e}")
    for name, package in (("rav1e", "rav1e"), ("librsvg", "librsvg-c")):
        try:
            found += crates(work, name, package)
        except Exception as e:  # noqa: BLE001
            failed.append(f"Rust packages of {name}: {e}")
    if failed:
        print("\n".join(failed))
        sys.exit(f"{len(failed)} failed, nothing written; run again with the same folder: {work}")

    users = {}
    for name, file, text in found:
        text = "\n".join(l.rstrip() for l in text.lstrip("\ufeff").replace("\f", "").splitlines()).strip("\n")
        user = f"{name} ({file})" if file else name
        users.setdefault(" ".join(text.split()), (text, []))[1].append(user)
    names = sorted({n.lower(): n for n, _, _ in found if ":" not in n}.values(), key=str.lower)
    line = "=" * 78
    parts = [
        "Licenses of the libraries built into the FFmpeg DLLs next to lama.exe.\n"
        "Made by tools/ffmpeg_licenses.py from the repository of each library, in the\n"
        f"version used by the build (github.com/BtbN/FFmpeg-Builds, {day[:12]}).\n\n"
        "Every text appears once, under the files it was found in. Some repositories\n"
        "also hold licenses of tools and options that are not in these DLLs, GPL ones\n"
        "among them; the build itself is an LGPL one (see README.txt). A few of the\n"
        "libraries serve only FFmpeg's own programs, which do not come with Lama.\n\n"
        "Libraries: " + ", ".join(names) + "."
    ]
    parts += [f"{line}\n" + "\n".join(u) + f"\n{line}\n\n{text}" for text, u in users.values()]
    OUT.write_text("\n\n\n".join(parts) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(names)} libraries, {len(users)} texts, {OUT.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
