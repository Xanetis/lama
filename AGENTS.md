# Lama: guide for AI assistants (and curious humans)

Lama is a lightweight Windows music player in the spirit of Winamp 2.x, made by
Xan & Claude. Rust (edition 2024, MSVC), egui/eframe on wgpu (DirectX 12),
FFmpeg for decoding, cpal for output. Windows 10/11 x64 only.

The person you work with may not be a programmer. Ask before installing or
downloading anything, explain in plain words, and answer in their language.

## Set up (once)

Check what is there first: `rustc --version` (1.95 or newer),
`C:\Program Files\LLVM\bin\libclang.dll`, the Visual Studio C++ build tools.
Missing ones, in PowerShell:

    winget install Rustlang.Rustup
    winget install LLVM.LLVM
    winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

FFmpeg is not in the repository. It has to be the 8.1 LGPL *shared* build:

    mkdir third_party
    curl.exe -L -o third_party\ffmpeg.zip https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip
    tar.exe -xf third_party\ffmpeg.zip -C third_party
    .\tools\ffmpeg-import-libs.cmd

The paths are in `.cargo/config.toml` (`FFMPEG_DIR`, `LIBCLANG_PATH`) and in
`tools/*.cmd`. A newer FFmpeg than 8.1 does not work with this `ffmpeg-next`.

## Build and check

    cargo build                  # target\debug\lama.exe, starts with a double click
    cargo test --lib             # all tests; no sound, no network needed
    cargo clippy --all-targets   # keep it clean
    cargo fmt

- Close a running Lama before building: Windows locks the exe.
- Debug builds keep their data in `%APPDATA%\Lama DEV`, release builds in
  `%APPDATA%\Lama`. Never test on the second one.
- `LAMA_QUIET=1` turns error dialogs off. Warn the person before you play any
  sound, and start at a low volume.
- `python tools/bad_radio.py FILE.mp3` is a local radio station with troubles;
  `python tools/bench.py` measures memory and CPU.

## Where things are

`NOTES.md` (Polish) has the module map, the threads and the path of the sound,
numbered decisions, and the traps already met: read "Architektura" and
"Pułapki" before a bigger change. `SPEC.md` (Polish) says what Lama should be.
Comments in the code refer to both, as "SPEC section 5" or "decision 38".

- `src/app.rs`: the app's state, actions, player, playlist and equalizer windows
- `src/audio/`: `engine.rs` (decoder thread, ring buffer, output), `decode.rs`
  (FFmpeg), `eq.rs` (equalizer), `remote.rs` (radio and network files),
  `suno.rs` and `suno.js` (Suno links: a hidden WebView2 with the site's own
  player, its sound taken live)
- `src/ui/`: windows, theme, icons, visualizer, library and radio views
- `src/lang.rs`: every text, always in Polish and English together

## Rules that keep it working

- Windows never change the state directly: they push an `Action`, and
  `LamaApp::act` runs it. Lock `State` before `Layout`, never the other way.
- Nothing slow in the audio callback or while drawing: no locks, files, network
  or allocation in the callback.
- No idle work: ask for a repaint only when something changes, and never for a
  minimized window.
- `stan.json` must stay readable by other versions: new fields need defaults,
  and new enum values in old fields would make an older Lama drop all settings.
- The number of equalizer bands (10) is part of the types and of the saved
  settings; the frequencies, Q, range and presets are free to change.
- The network is used only after the person presses play.
- The sound of Suno links is never written to disk, and nothing is decrypted or
  worked around: Lama is a player, not a downloader.
- Ask before adding a dependency. Its license must be allowed in `deny.toml`.

## License

Apache 2.0. Keep `LICENSE`, `NOTICE` and the notes at the top of the files, and
say in changed files that you changed them. FFmpeg (LGPL), the Arimo font (OFL)
and the Rust crates have licenses of their own, in `licenses/`.
