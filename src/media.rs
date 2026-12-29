// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Windows media overlay and media keys (System Media Transport Controls)
//! through `souvlaki` (SPEC section 9). Proven in `examples/spike_media.rs`.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui;
use souvlaki::{MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};

pub use souvlaki::{MediaControlEvent, SeekDirection};

use crate::audio::PlayState;

pub struct Media {
    controls: MediaControls,
    events: Receiver<MediaControlEvent>,
}

impl Media {
    /// Connects to the overlay through the native window titled `title`.
    /// Events wake `ctx`; they are handled in `App::logic`, which also runs
    /// while the app is minimized.
    pub fn new(ctx: &egui::Context, title: &str) -> Result<Self, String> {
        let hwnd = crate::win32::find_thread_window(title).ok_or("brak okna")?;
        let config = PlatformConfig {
            display_name: "Lama",
            dbus_name: "lama",
            hwnd: Some(hwnd.as_ptr()),
        };
        let mut controls = MediaControls::new(config).map_err(|e| format!("{e:?}"))?;
        let (tx, events) = channel();
        let ctx = ctx.clone();
        controls
            .attach(move |event| {
                let _ = tx.send(event);
                ctx.request_repaint();
            })
            .map_err(|e| format!("{e:?}"))?;
        Ok(Self { controls, events })
    }

    pub fn events(&self) -> Vec<MediaControlEvent> {
        self.events.try_iter().collect()
    }

    pub fn set_metadata(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        duration: Option<Duration>,
    ) {
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(title),
            artist: Some(artist),
            album: Some(album),
            cover_url: None,
            duration,
        });
    }

    pub fn set_playback(&mut self, state: PlayState, position: Duration) {
        let progress = Some(MediaPosition(position));
        let playback = match state {
            PlayState::Stopped => MediaPlayback::Stopped,
            PlayState::Playing => MediaPlayback::Playing { progress },
            PlayState::Paused => MediaPlayback::Paused { progress },
        };
        let _ = self.controls.set_playback(playback);
    }
}
