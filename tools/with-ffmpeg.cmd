@echo off
rem Runs a program with the FFmpeg DLLs from third_party on PATH.
rem Used as the cargo runner for `cargo run` and `cargo test` (.cargo/config.toml).
set "PATH=%~dp0..\third_party\ffmpeg-n8.1-latest-win64-lgpl-shared-8.1\bin;%PATH%"
%*
