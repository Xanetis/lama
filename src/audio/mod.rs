// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Audio: FFmpeg decoding and the playback engine.

pub mod decode;
pub mod devices;
pub mod engine;
pub mod eq;
pub mod remote;
pub mod suno;

pub use decode::{OutFormat, TrackInfo, probe};
pub use engine::{Engine, Hooks, LocalFile, NextTrack, PlayState, Status};
pub use remote::{Problem, is_address};
