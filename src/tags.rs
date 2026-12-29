// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Reading tags and durations off the UI thread (SPEC section 3: `lofty`
//! first, FFmpeg for what it does not know).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use eframe::egui;
use lofty::config::ParseOptions;
use lofty::prelude::*;
use lofty::probe::Probe;

use crate::audio::suno;
use crate::queue::EntryId;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<Duration>,
    /// The song's id at Suno, if the file comes from there.
    pub suno: Option<String>,
}

/// Tags of one file; `None` when neither lofty nor FFmpeg can read it
/// (missing or not audio: shown greyed out).
pub fn read(path: &Path) -> Option<Tags> {
    let from_lofty = read_lofty(path);
    // lofty reads tags fast, but does not know every format (e.g. Matroska,
    // WMA) and some files carry no usable length; FFmpeg fills the gaps.
    if let Some(t) = &from_lofty
        && t.duration.is_some()
    {
        return from_lofty;
    }
    let probed = crate::audio::probe(path).ok().map(|i| Tags {
        title: i.title,
        artist: i.artist,
        album: i.album,
        duration: i.duration,
        suno: None,
    });
    match (from_lofty, probed) {
        (Some(l), Some(p)) => Some(Tags {
            title: l.title.or(p.title),
            artist: l.artist.or(p.artist),
            album: l.album.or(p.album),
            duration: p.duration,
            suno: l.suno,
        }),
        (l, p) => p.or(l),
    }
}

fn read_lofty(path: &Path) -> Option<Tags> {
    let options = ParseOptions::new().read_cover_art(false);
    let file = Probe::open(path).ok()?.options(options).read().ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag());
    let text = |s: Option<std::borrow::Cow<'_, str>>| {
        s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
    };
    let duration = file.properties().duration();
    Some(Tags {
        title: tag.and_then(|t| text(t.title())),
        artist: tag.and_then(|t| text(t.artist())),
        album: tag.and_then(|t| text(t.album())),
        duration: (!duration.is_zero()).then_some(duration),
        // A WAV file has it only in the older of its two kinds of tags.
        suno: file
            .tags()
            .iter()
            .find_map(|t| suno::id_in_comment(&t.comment()?)),
    })
}

/// Results are handed over in batches this far apart: a queue of tens of
/// thousands must not repaint the player for every file.
pub const GATHER: Duration = Duration::from_millis(50);

/// A background thread that reads tags for queue entries.
pub struct TagReader {
    jobs: Sender<(EntryId, PathBuf)>,
    results: Receiver<(EntryId, Option<Tags>)>,
}

impl TagReader {
    /// Results wake `ctx` (the player window handles them).
    pub fn new(ctx: egui::Context) -> Self {
        let (jobs, job_rx) = mpsc::channel::<(EntryId, PathBuf)>();
        let (result_tx, results) = mpsc::channel();
        thread::Builder::new()
            .name("lama-tags".into())
            .spawn(move || {
                for (id, path) in job_rx {
                    if result_tx.send((id, read(&path))).is_err() {
                        return;
                    }
                    ctx.request_repaint_after_for(GATHER, egui::ViewportId::ROOT);
                }
            })
            .expect("tag reader thread");
        Self { jobs, results }
    }

    /// Network addresses say who they are once they play.
    pub fn request(&self, id: EntryId, path: PathBuf) {
        if crate::audio::is_address(&path) {
            return;
        }
        let _ = self.jobs.send((id, path));
    }

    pub fn results(&self) -> Vec<(EntryId, Option<Tags>)> {
        self.results.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generated test files (see NOTES.md, test 2); skipped when absent.
    #[test]
    fn reads_tags_and_durations_of_test_files() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            return;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let tags = read(&path);
            if name.contains("zepsuty") {
                assert!(tags.is_none(), "{name}: broken file must not be readable");
            } else {
                let d = tags
                    .unwrap_or_else(|| panic!("{name}: unreadable"))
                    .duration
                    .unwrap_or_else(|| panic!("{name}: no duration"));
                // Raw ADTS AAC stores no length: every reader estimates it
                // from the bitrate (lofty says 6.22 s for 6.04 s of audio).
                let tolerance = if name.ends_with(".aac") { 0.3 } else { 0.15 };
                assert!((d.as_secs_f64() - 6.0).abs() < tolerance, "{name}: {d:?}");
            }
        }
    }
}
