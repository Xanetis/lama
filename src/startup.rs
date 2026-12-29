// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! What happens around the player itself: the log, the check for FFmpeg,
//! and a word to the user when Lama cannot start or has crashed. A GUI
//! program has no console, so without this it would just vanish.

use std::path::PathBuf;

use crate::{app, lang, log, persist};

pub fn start() {
    let data_dir = persist::data_dir();
    if let Some(dir) = &data_dir {
        log::init(dir);
    }
    let saved = data_dir.as_deref().map(persist::load_state);
    let saved = saved.unwrap_or_default();
    lang::set(saved.language.unwrap_or_else(lang::Lang::of_system));
    log::catch_panics(crashed);

    // FFmpeg is linked to be loaded when first used (build.rs), so Lama gets
    // this far without it.
    #[cfg(windows)]
    {
        let missing = crate::win32::load_dlls(env!("LAMA_FFMPEG_DLLS").split(';'));
        if !missing.is_empty() {
            log::line(&format!("cannot load: {}", missing.join(", ")));
            tell(&lang::dlls_missing(&missing));
            std::process::exit(1);
        }
    }

    if let Err(e) = app::run(data_dir, saved) {
        let file = log::line(&format!("cannot open the window: {e}"));
        tell(&lang::cannot_start(&e.to_string(), file.as_deref()));
        std::process::exit(1);
    }
}

fn crashed(file: Option<PathBuf>) {
    tell(&lang::crashed(file.as_deref()));
}

fn tell(text: &str) {
    // For tools/bench.py: no message boxes, which make a sound and wait.
    if std::env::var_os("LAMA_QUIET").is_some() {
        return;
    }
    #[cfg(windows)]
    crate::win32::message(text, crate::win32::Message::Error);
    #[cfg(not(windows))]
    eprintln!("{text}");
}
