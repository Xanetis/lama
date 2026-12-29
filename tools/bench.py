# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Xanetis
"""Measures lama.exe (SPEC section 12): start-up time, memory, CPU, GPU memory.

    python tools/bench.py target/release/lama.exe MUSIC_FILE [options]

    --cases a,b     which cases (default: all), see CASES
    --seconds N     how long CPU is measured in each case (default 12)
    --env NAME=VAL  environment of Lama, e.g. WGPU_BACKEND=dx12 (repeatable)
    --device ID     playback device id, e.g. of a silent virtual one
    --label TEXT    printed with the results

Lama runs on a data folder of its own, with the volume at zero; it closes
the usual way after each case. Its windows do show up on the screen.
"""

import argparse
import ctypes
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

k32 = ctypes.WinDLL("kernel32", use_last_error=True)
u32 = ctypes.WinDLL("user32", use_last_error=True)

EQ_ON = {
    "enabled": True,
    "preamp_db": -6.0,
    "bands_db": [6.0, 5.0, 4.0, 2.0, 1.0, -1.0, 2.0, 3.0, 4.0, 5.0],
}
# name: (plays, equalizer, visualizer, minimized)
CASES = {
    "idle": (False, False, "Bars", False),
    "play": (True, False, "Bars", False),
    "play+eq": (True, True, "Bars", False),
    "play+eq scope": (True, True, "Scope", False),
    "play+eq minimized": (True, True, "Bars", True),
}


class MEM(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS_EX2"""

    _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [
        (n, ctypes.c_size_t)
        for n in (
            "peak_ws", "ws", "a", "b", "c", "d", "pagefile", "peak_pagefile",
            "private", "private_ws",
        )
    ] + [("shared_commit", ctypes.c_uint64)]


k32.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD]
k32.GetProcessTimes.argtypes = [w.HANDLE] + [ctypes.POINTER(w.FILETIME)] * 4
WNDENUM = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)


def windows_of(pid):
    found = []

    def each(hwnd, _):
        owner = w.DWORD()
        u32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and u32.IsWindowVisible(hwnd):
            text = ctypes.create_unicode_buffer(99)
            u32.GetWindowTextW(hwnd, text, 99)
            if text.value.startswith("Lama"):
                # The player window of a development build is "Lama DEV".
                found.append((text.value.replace("Lama DEV", "Lama"), hwnd))
        return True

    u32.EnumWindows(WNDENUM(each), 0)
    return dict(found)


def cpu_seconds(handle):
    t = [w.FILETIME() for _ in range(4)]
    k32.GetProcessTimes(handle, *map(ctypes.byref, t))
    return sum((x.dwHighDateTime << 32 | x.dwLowDateTime) / 1e7 for x in t[2:])


def memory(handle):
    m = MEM()
    m.cb = ctypes.sizeof(m)
    if not k32.K32GetProcessMemoryInfo(handle, ctypes.byref(m), m.cb):
        raise ctypes.WinError(ctypes.get_last_error())
    return m


def gpu_memory(pid):
    """Dedicated and shared, in MB."""
    script = (
        "$ErrorActionPreference='SilentlyContinue';"
        f"foreach($k in 'Dedicated','Shared'){{$s=(Get-Counter \"\\GPU Process Memory(pid_{pid}_*)\\$k Usage\")"
        ".CounterSamples|Measure-Object CookedValue -Sum;[int]($s.Sum/1MB)}"
    )
    out = subprocess.run(["powershell", "-NoProfile", "-Command", script],
                         capture_output=True, text=True).stdout.split()
    return out if len(out) == 2 else ["?", "?"]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("exe", type=Path)
    p.add_argument("music", help="a file or a network address")
    p.add_argument("--cases", default=",".join(CASES))
    p.add_argument("--seconds", type=float, default=12)
    p.add_argument("--env", action="append", default=[])
    p.add_argument("--device")
    p.add_argument("--label", default="")
    p.add_argument("--load", type=int, default=0,
                   help="keep this many processor threads busy meanwhile")
    p.add_argument("--trace", action="store_true",
                   help="how regularly the player window was drawn, and the sound")
    a = p.parse_args()
    exe = a.exe.resolve()
    music = a.music if "://" in a.music else Path(a.music).resolve()
    print(f"# {a.label or exe}  {' '.join(a.env)}")
    print(f"{'case':18} {'start ms':>8} {'priv.WS':>8} {'WS':>6} {'commit':>7} "
          f"{'GPU ded':>8} {'GPU shr':>8} {'CPU % of a core':>16}")
    for case in a.cases.split(","):
        plays, eq, vis, minimized = CASES[case]
        data = Path(tempfile.mkdtemp(prefix="lama-bench-"))
        state = {"volume": 0.0, "language": "En", "vis_mode": vis, "repeat": "All"}
        if eq:
            state["eq"] = EQ_ON
        if a.device:
            state["device"] = {"id": a.device, "name": "bench"}
        for name in ("Lama", "Lama DEV"):
            (data / name).mkdir()
            (data / name / "stan.json").write_text(json.dumps(state), encoding="utf-8")
        env = dict(os.environ, APPDATA=str(data), LAMA_QUIET="1", **dict(e.split("=", 1) for e in a.env))
        if a.trace:
            env["LAMA_TRACE"] = str(data / "trace.txt")
        busy = [subprocess.Popen([sys.executable, "-c", "while True: pass"])
                for _ in range(a.load)]
        t0 = time.perf_counter()
        proc = subprocess.Popen([str(exe)] + ([str(music)] if plays else []), env=env)
        try:
            while "Lama" not in windows_of(proc.pid):
                if proc.poll() is not None or time.perf_counter() - t0 > 20:
                    raise RuntimeError("Lama did not start")
                time.sleep(0.001)
            start = (time.perf_counter() - t0) * 1000
            handle = int(proc._handle)
            time.sleep(4)
            if plays and "://" in a.music:
                # An address waits for "play": X, down and up.
                hwnd = windows_of(proc.pid)["Lama"]
                u32.PostMessageW(hwnd, 0x0100, 0x58, 0x002D0001)
                u32.PostMessageW(hwnd, 0x0101, 0x58, 0xC02D0001)
                time.sleep(5)
            if minimized:
                u32.ShowWindow(windows_of(proc.pid)["Lama"], 7)  # SW_SHOWMINNOACTIVE
                time.sleep(2)
            c0, t1 = cpu_seconds(handle), time.perf_counter()
            time.sleep(a.seconds)
            cpu = (cpu_seconds(handle) - c0) / (time.perf_counter() - t1) * 100
            m = memory(handle)
            ded, shr = gpu_memory(proc.pid)
            mb = 1024 * 1024
            print(f"{case:18} {start:8.0f} {m.private_ws / mb:8.0f} {m.ws / mb:6.0f} "
                  f"{m.private / mb:7.0f} {ded:>8} {shr:>8} {cpu:16.2f}", flush=True)
        finally:
            for b in busy:
                b.kill()
            for hwnd in windows_of(proc.pid).values():
                u32.PostMessageW(hwnd, 0x0010, 0, 0)  # WM_CLOSE
            try:
                proc.wait(8)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            if a.trace and (data / "trace.txt").exists():
                print("   ", "\n    ".join(
                    (data / "trace.txt").read_text(encoding="utf-8").splitlines()[:14]))
            log = next((data / "Lama").glob("logs/*"), None)
            if log:
                print(log.read_text(encoding="utf-8")[:3500])
            shutil.rmtree(data, ignore_errors=True)


if __name__ == "__main__":
    main()
