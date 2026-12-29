# Lama: build it yourself, change what you like

*(Po polsku: [BUDOWANIE.md](BUDOWANIE.md))*

Lama is our lightweight music player for Windows, in the spirit of Winamp 2.x,
made by **Xan & Claude**. This is the whole source code: Rust, with
no web page for a window. Have fun with it. :)

The quickest way, if you have an AI assistant that works on files (such as
Claude Code): download the code, open its folder in the assistant and say:

> Read AGENTS.md, install what is missing (ask before each installation), and
> build Lama. Then run the tests.

From there it is up to you, for example:

> Add a "Lo-fi" preset to the equalizer, and make the sliders go to ±15 dB
> instead of ±12.

## Building it yourself

You need 64-bit Windows 10 or 11, a few GB of space and an internet
connection. Type the commands in PowerShell.

**1. Tools (once).** Rust, LLVM and Microsoft's compiler:

    winget install Rustlang.Rustup
    winget install LLVM.LLVM
    winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

Skip the third one if you have Visual Studio with C++. Then **close PowerShell
and open it again**, in the folder with the code (in Explorer: right click on
an empty place > "Open in Terminal").

**2. FFmpeg (once).** It decodes the music. It is not in the repository; download
it into the `third_party` folder:

    mkdir third_party
    curl.exe -L -o third_party\ffmpeg.zip https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip
    tar.exe -xf third_party\ffmpeg.zip -C third_party
    .\tools\ffmpeg-import-libs.cmd

It has to be the **8.1, lgpl, shared** build. If the link stops working, look
for it at https://github.com/BtbN/FFmpeg-Builds/releases; if the folder then has
another name, change it in `.cargo\config.toml` and in the two `.cmd` files in
`tools`.

**3. Build.** The first time takes a few minutes, later ones some seconds:

    cargo build

The program is `target\debug\lama.exe`; start it with a double click. It has a
red "DEV" badge and settings of its own (`%APPDATA%\Lama DEV`), so it does not
touch those of a regular Lama. Close Lama before you build again: Windows does
not let a running program be replaced.

A faster version for everyday use: `cargo build --release`, the result is in
`target\release`. `python tools\package.py` makes a folder you can take to
another computer (needs Python).

## Where things are

| I want to change | File |
|---|---|
| equalizer: filters, frequencies, presets, limiter | `src/audio/eq.rs` |
| the equalizer window, its sliders, keyboard shortcuts | `src/app.rs` |
| visualizer | `src/ui/visualizer.rs` |
| colors, font, sizes | `src/ui/theme.rs` |
| drawings on the buttons | `src/ui/icons.rs` |
| every text, in Polish and in English | `src/lang.rs` |
| library and radio | `src/library.rs`, `src/ui/library_view.rs`, `src/ui/radio_view.rs` |
| Suno links | `src/audio/suno.rs`, `src/audio/suno.js` |
| playback and decoding | `src/audio/engine.rs`, `src/audio/decode.rs` |

How it all fits together, and why it is done this way, is in `NOTES.md`; what
Lama is meant to be is in `SPEC.md`. Both are in Polish, but the comments in the
code are in English, and `AGENTS.md` has the most important rules in English.

## The equalizer, for a start

Everything is in `src/audio/eq.rs`:

- `built_in_presets()`: the presets, each with a name, a preamp and ten bands in
  dB. The easiest first change: copy one entry and put in your own numbers.
- `BANDS_HZ` and `BAND_LABELS`: the frequencies, and the labels under the
  sliders.
- `PEAK_Q`: the width of a band; a smaller number is wider and gentler.
- `MAX_DB`: the range of the sliders.
- `LIMIT_KNEE`: how loud it gets before the limiter starts rounding off peaks.
- `Biquad::new`: the filters themselves (RBJ's "Audio EQ Cookbook").

The number of bands (10) is part of the types and of the saved settings, so
changing it is a bigger job. **Turn the volume down when you experiment**: a
mistake in a filter can make a very loud squeal.

After a change, check that nothing broke:

    cargo test --lib

## License: what you may do

The code is under the Apache License 2.0: change it, use it, pass it on. When
you pass it on, include `LICENSE` and `NOTICE`, keep the notes at the top of the
files, and say which files you changed. FFmpeg, the Arimo font and the Rust
libraries have licenses of their own, in the `licenses` folder.
