// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! What survives a restart (SPEC section 7): the queue as `last_queue.m3u8`
//! (UTF-8, readable by other players) and everything else in `stan.json`,
//! both in `%APPDATA%\Lama` (`Lama DEV` for development builds, SPEC §15).
//! Files are written to a temporary name and renamed, so a crash mid-write
//! never leaves a half-written file behind.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audio::devices::DeviceChoice;
use crate::audio::eq::{EqSettings, Preset};
use crate::lang::Lang;
use crate::library::{LibraryConfig, Sort, View};
use crate::playlist;
use crate::queue::{Entry, Repeat};
use crate::stations::Station;
use crate::ui::visualizer::VisMode;

pub const QUEUE_FILE: &str = "last_queue.m3u8";
pub const STATE_FILE: &str = "stan.json";

/// The app's data folder, created if needed.
pub fn data_dir() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) {
        "Lama DEV"
    } else {
        "Lama"
    };
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(name);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Writes through a temporary file and a rename.
pub fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    // Next to the file, under a name nobody else uses: playlists live in the
    // user's own folders.
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".lama-tmp");
    let done = std::fs::write(&tmp, contents).and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    done
}

// --- Everything else (stan.json) ------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedState {
    /// `None`: not chosen yet (first start).
    pub language: Option<Lang>,
    /// Playback device; `None`: never chosen, the Windows default.
    pub device: Option<DeviceChoice>,
    pub volume: f32,
    pub repeat: Repeat,
    pub show_remaining: bool,
    pub vis_mode: VisMode,
    pub eq: EqSettings,
    pub eq_presets: Vec<Preset>,
    pub eq_preset: Option<String>,
    /// Queue position of the current track.
    pub current: Option<usize>,
    /// Where it was paused or stopped, in whole seconds.
    pub position_secs: u64,
    /// The shuffled play order, so "previous" retraces it after a restart.
    pub shuffle_order: Option<Vec<usize>>,
    pub layout: Option<SavedLayout>,
    pub library: LibraryConfig,
    pub library_view: View,
    pub library_sort: Sort,
    /// The "Radio" tab was open. Not a `View`: 1.0 would not know it and
    /// would drop all the settings.
    pub library_radio: bool,
    pub stations: Vec<Station>,
    /// Playlist files used lately, the latest first.
    pub playlists: Vec<PathBuf>,
}

impl Default for SavedState {
    fn default() -> Self {
        Self {
            language: None,
            device: None,
            volume: 0.8,
            repeat: Repeat::Off,
            show_remaining: false,
            vis_mode: VisMode::Bars,
            eq: EqSettings::default(),
            eq_presets: Vec::new(),
            eq_preset: None,
            current: None,
            position_secs: 0,
            shuffle_order: None,
            layout: None,
            library: LibraryConfig::default(),
            library_view: View::Tracks,
            library_sort: Sort::Title,
            library_radio: false,
            stations: Vec::new(),
            playlists: Vec::new(),
        }
    }
}

/// Window arrangement, in egui points at `scale`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedLayout {
    /// [x, y, width, height] for player, EQ, playlist, library.
    pub rects: [[f32; 4]; 4],
    pub open: [bool; 4],
    pub scale: f32,
    pub snap_threshold: f32,
}

impl Default for SavedLayout {
    fn default() -> Self {
        Self {
            rects: [[0.0; 4]; 4],
            open: [true; 4],
            scale: 1.0,
            snap_threshold: 18.0,
        }
    }
}

/// Saved state, or the defaults when there is none or it cannot be read.
pub fn load_state(dir: &Path) -> SavedState {
    std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .map(|mut s: SavedState| {
            // Saved before there was a choice: Lama spoke Polish.
            s.language.get_or_insert(Lang::Pl);
            s
        })
        .unwrap_or_default()
}

pub fn save_state(dir: &Path, state: &SavedState) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    write_atomic(&dir.join(STATE_FILE), json.as_bytes())
}

pub fn load_queue(dir: &Path) -> Vec<Entry> {
    playlist::load(&dir.join(QUEUE_FILE))
        .map(|l| l.entries)
        .unwrap_or_default()
}

pub fn save_queue(dir: &Path, entries: &[Entry]) -> std::io::Result<()> {
    write_atomic(
        &dir.join(QUEUE_FILE),
        playlist::format(entries, None).as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trip_and_bad_files() {
        let dir = std::env::temp_dir().join(format!("lama-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = SavedState {
            language: Some(Lang::En),
            device: Some(DeviceChoice {
                id: "wasapi:{0.0.0}".into(),
                name: "Słuchawki".into(),
            }),
            volume: 0.42,
            repeat: Repeat::All,
            show_remaining: true,
            vis_mode: VisMode::Scope,
            eq: EqSettings {
                enabled: true,
                preamp_db: -3.0,
                bands_db: [1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.5],
            },
            eq_presets: vec![Preset {
                name: "Mój bas".into(),
                preamp_db: -2.0,
                bands_db: [6.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            }],
            eq_preset: Some("Mój bas".into()),
            current: Some(3),
            position_secs: 97,
            shuffle_order: Some(vec![3, 0, 2, 1]),
            layout: Some(SavedLayout::default()),
            library: LibraryConfig {
                roots: vec![PathBuf::from(r"D:\Muzyka"), PathBuf::from(r"E:\")],
                excluded: vec![PathBuf::from(r"D:\Muzyka\Sample")],
                min_secs: 45,
            },
            library_view: View::Folders,
            library_sort: Sort::Artist,
            library_radio: true,
            stations: vec![
                Station {
                    name: Some("Radio Żółw".into()),
                    address: "https://example.com/zolw?a=1".into(),
                },
                Station {
                    name: None,
                    address: "http://example.com:8000/live".into(),
                },
            ],
            playlists: vec![PathBuf::from(r"D:\Listy\Impreza.m3u8")],
        };
        save_state(&dir, &state).unwrap();
        assert_eq!(load_state(&dir), state);

        // Damaged file: defaults, no crash.
        std::fs::write(dir.join(STATE_FILE), "{ to nie jest json").unwrap();
        assert_eq!(load_state(&dir), SavedState::default());
        // Older file with fewer fields: missing ones get defaults.
        std::fs::write(dir.join(STATE_FILE), r#"{"volume": 0.5}"#).unwrap();
        assert_eq!(load_state(&dir).volume, 0.5);
        assert_eq!(load_state(&dir).repeat, Repeat::Off);
        assert_eq!(load_state(&dir).language, Some(Lang::Pl));
        std::fs::remove_dir_all(&dir).ok();
    }
}
