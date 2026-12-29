// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Lama: a lightweight music player for Windows.

pub mod app;
pub mod audio;
pub mod backup;
pub mod diag;
pub mod docking;
#[cfg(windows)]
mod drop_target;
pub mod lang;
pub mod library;
pub mod log;
pub mod media;
pub mod persist;
pub mod playlist;
pub mod presence;
pub mod queue;
pub mod startup;
pub mod stations;
pub mod tags;
pub mod ui;
pub mod watch;
#[cfg(windows)]
pub mod win32;

/// Shown under "About" and in the log.
pub const VERSION: &str = if cfg!(debug_assertions) {
    concat!(env!("CARGO_PKG_VERSION"), " (dev)")
} else {
    env!("CARGO_PKG_VERSION")
};
