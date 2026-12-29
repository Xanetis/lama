# Lama

<img src="assets/logo/lama_logo.png" alt="Lama: a green llama next to a gravestone that says R.I.P. v2.9x 2003" width="420">

A lightweight music player for Windows, in the spirit of Winamp 2.x: plays
reliably, starts instantly, stays out of the way of your CPU and RAM.
Made by **Xan & Claude**.

*Po polsku: program mówi po polsku i po angielsku, a instrukcja jest w paczce.
Jak zbudować Lamę samemu: [docs/BUDOWANIE.md](docs/BUDOWANIE.md).*

> **This is an alpha** (1.2.0-alpha), tested mostly on one computer with
> Windows 11. It works well for us; it may still surprise you.

## Download

Take the `.zip` from [Releases](https://github.com/Xanetis/lama/releases),
unpack the whole folder anywhere and run `lama.exe`. There is nothing to
install. It needs a 64-bit Windows 10 or 11. The program is not signed, so
Windows may show "Windows protected your PC" the first time.

## What it does

- plays practically every audio format (through FFmpeg), without gaps between
  songs,
- four windows that snap together: player, equalizer, playlist, library,
- a queue that behaves like Winamp's, playlists as plain `.m3u8` files,
- a library of your folders that notices new and removed files by itself,
- a 10-band equalizer with presets, a spectrum analyzer and an oscilloscope,
- internet radio and remote files, with your own list of stations,
- links to songs on Suno (alpha, see below),
- media keys and the Windows media overlay; Polish and English,
- no telemetry, no updates behind your back: it goes online only when you play
  something that is online.

About 60 MB of memory while playing, no CPU use when paused.

Keys: Z previous, X play, C pause, V stop, B next, Space pause/play,
Left/Right seek 5 s, Ctrl+V adds a copied address.

## Suno links

Paste a link to a public song (`suno.com/song/…`). If the song is in your library
as a file downloaded from Suno, the file plays. Otherwise the player that Suno
publishes for embedding plays it in a browser window that is not shown
(WebView2), and Lama passes its sound live through the equalizer.

Lama is a player, not a downloader: nothing is saved, decrypted or logged in to,
and it is not going to change. Lama is not affiliated with Suno, and using
Suno is subject to Suno's own terms.

## Building

Step by step: [docs/BUILDING.md](docs/BUILDING.md). In short: Rust stable (MSVC),
the Visual Studio C++ build tools, LLVM (for libclang) and an FFmpeg 8.1 **LGPL
shared** build unpacked into `third_party/`. Then:

```
cargo build                       # target\debug\lama.exe
cargo test --lib
python tools/package.py           # the portable package, in dist/
python tools/licenses.py          # after changing dependencies, Rust or FFmpeg
python tools/ffmpeg_licenses.py   # after changing FFmpeg (needs the network)
```

Debug builds keep their settings in `%APPDATA%\Lama DEV`, release builds in
`%APPDATA%\Lama`.

Small programs used to try things out are in `examples/`:

```
cargo run --example spike_windows   # docking windows
cargo run --example spike_media     # Windows media overlay
cargo run --example spike_audio -- [--check] <files>...   # FFmpeg -> cpal
cargo run --example spike_radio -- <addresses>...         # internet radio, no sound
cargo run --example suno_listen -- <address>              # a Suno link, loudness only
python tools/bad_radio.py <file.mp3>                      # a local station with troubles
```

What Lama should be is in `SPEC.md`; decisions, architecture, traps and
measurements are in `NOTES.md` (both in Polish). `AGENTS.md` is a short guide in
English, for AI assistants and curious humans.

## Authors and license

Made by Xan & Claude. Copyright 2026 Xanetis. Developed with substantial help
from Claude (Anthropic).

Licensed under the Apache License, Version 2.0 (`LICENSE`). Redistributions
must keep the `NOTICE` file. FFmpeg (LGPL) comes as separate, unmodified DLL
files; its source code is attached to the releases. All third-party licenses are
in `licenses/`.

Winamp is a trademark of its respective owner. Lama is not affiliated with it
and contains nothing of it.
