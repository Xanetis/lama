// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The settings in one `.zip` (SPEC section 15): `stan.json`, the queue and
//! the playlists Lama knows. Music files are not in it.
//!
//! The archive is written without compression, so this needs no library;
//! only archives like that are read back.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use crate::audio::devices;
use crate::persist::{self, QUEUE_FILE, STATE_FILE, SavedState};
use crate::playlist;

/// Made before anything is replaced, in the data folder.
pub const SAFETY_COPY: &str = "przed przywróceniem.zip";
const PLAYLISTS: &str = "playlisty/";
/// Settings are small; something larger is not a backup.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// A backup that has been read and makes sense.
#[derive(Clone, Debug)]
pub struct Backup {
    state: SavedState,
    queue: String,
    /// Playlists: where each one was, and its text.
    playlists: Vec<(PathBuf, String)>,
}

/// Packs what is saved in `dir` into the archive `to`.
pub fn save(dir: &Path, to: &Path) -> Result<()> {
    let state = persist::load_state(dir);
    let queue = playlist::format(&persist::load_queue(dir), None);
    let mut files = vec![
        (STATE_FILE.to_owned(), std::fs::read(dir.join(STATE_FILE))?),
        (QUEUE_FILE.to_owned(), queue.into_bytes()),
    ];
    for (i, path) in state.playlists.iter().enumerate() {
        // One on a drive that is away now is left out.
        if let Ok(list) = playlist::load(path) {
            // Full paths: the copy is not in the playlist's own folder.
            let text = playlist::format(&list.entries, None);
            let name = format!("{PLAYLISTS}{:02} {}.m3u8", i + 1, playlist::name(path));
            files.push((name, text.into_bytes()));
        }
    }
    persist::write_atomic(to, &pack(&files))
}

/// Reads an archive. Nothing is changed yet.
pub fn load(from: &Path) -> Result<Backup> {
    if std::fs::metadata(from)?.len() > MAX_BYTES {
        return Err(damaged());
    }
    let files = unpack(&std::fs::read(from)?).ok_or_else(damaged)?;
    let text = |name: &str| {
        let (_, bytes) = files.iter().find(|(n, _)| n == name)?;
        String::from_utf8(bytes.clone()).ok()
    };
    let state = text(STATE_FILE).ok_or_else(damaged)?;
    let state: SavedState = serde_json::from_str(&state).map_err(|_| damaged())?;
    let mut playlists = Vec::new();
    for (i, path) in state.playlists.iter().enumerate() {
        let number = format!("{PLAYLISTS}{:02} ", i + 1);
        let found = files.iter().find(|(n, _)| n.starts_with(&number));
        // The path comes from the file: only ever a playlist is written there.
        if let Some((_, bytes)) = found
            && playlist::is_playlist(path)
            && let Ok(text) = String::from_utf8(bytes.clone())
        {
            playlists.push((path.clone(), text));
        }
    }
    Ok(Backup {
        state,
        queue: text(QUEUE_FILE).unwrap_or_default(),
        playlists,
    })
}

fn damaged() -> Error {
    ErrorKind::InvalidData.into()
}

/// Puts a backup in place of what is in `dir`; Lama must not be using it.
/// What was there goes to `SAFETY_COPY` first. Playlists that exist are left
/// alone, the others come back.
pub fn restore(dir: &Path, backup: Backup) -> Result<()> {
    if dir.join(STATE_FILE).exists() {
        save(dir, &dir.join(SAFETY_COPY))?;
    }
    let mut state = backup.state;
    // From another computer: its sound device does not exist here.
    if let Some(d) = &state.device
        && !devices::list().iter().any(|here| here.choice.id == d.id)
    {
        state.device = None;
    }
    for (path, text) in backup.playlists {
        if path.exists() {
            continue;
        }
        let entries = playlist::parse(&text, Path::new("")).entries;
        let place = if path.parent().is_some_and(Path::is_dir) {
            path.clone()
        } else {
            free_place(&dir.join("playlisty"), &playlist::name(&path))
        };
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder)?;
        }
        playlist::save(&place, &entries)?;
        for p in state.playlists.iter_mut().filter(|p| **p == path) {
            *p = place.clone();
        }
    }
    let queue = playlist::parse(&backup.queue, Path::new("")).entries;
    persist::save_queue(dir, &queue)?;
    persist::save_state(dir, &state)
}

fn free_place(folder: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => folder.join(format!("{name}.m3u8")),
            n => folder.join(format!("{name} ({n}).m3u8")),
        })
        .find(|p| !p.exists())
        .expect("some number is free")
}

// --- Zip, only stored files -----------------------------------------------------

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
/// File names are in UTF-8.
const UTF8: u16 = 1 << 11;

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Now, as zip archives keep it: time, date.
fn dos_time() -> (u16, u16) {
    #[cfg(windows)]
    let [y, mo, d, h, mi, s] = crate::win32::local_time();
    #[cfg(not(windows))]
    let [y, mo, d, h, mi, s] = [1980u16, 1, 1, 0, 0, 0];
    let years = y.saturating_sub(1980).min(127);
    (
        (h << 11) | (mi << 5) | (s / 2),
        (years << 9) | (mo << 5) | d,
    )
}

fn pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (time, date) = dos_time();
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes) in files {
        let start = out.len() as u32;
        // The part that the local and the central header have in common.
        let mut common = Vec::new();
        for v in [20, UTF8, 0, time, date] {
            common.extend(v.to_le_bytes());
        }
        let len = bytes.len() as u32;
        for v in [crc32(bytes), len, len] {
            common.extend(v.to_le_bytes());
        }
        common.extend((name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());

        out.extend(LOCAL.to_le_bytes());
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(bytes);

        directory.extend(CENTRAL.to_le_bytes());
        directory.extend(20u16.to_le_bytes());
        directory.extend(&common);
        // Comment length, disk, internal and external attributes.
        directory.extend([0; 10]);
        directory.extend(start.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    let count = (files.len() as u16).to_le_bytes();
    out.extend(&directory);
    out.extend(END.to_le_bytes());
    out.extend([0; 4]);
    out.extend(count);
    out.extend(count);
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    let bytes = b.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes(bytes.try_into().ok()?)))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let bytes = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// The files of an archive, or nothing if it is damaged, compressed or not
/// an archive at all.
fn unpack(zip: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    // The end record is last, but for a comment of up to 64 KB.
    let last = zip.len().checked_sub(22)?;
    let end = (last.saturating_sub(0xFFFF)..=last)
        .rev()
        .find(|&i| u32_at(zip, i) == Some(END))?;
    let count = u16_at(zip, end + 10)?;
    let mut at = u32_at(zip, end + 16)? as usize;
    let mut files = Vec::new();
    for _ in 0..count {
        if u32_at(zip, at)? != CENTRAL || u16_at(zip, at + 10)? != 0 {
            return None;
        }
        let crc = u32_at(zip, at + 16)?;
        let len = u32_at(zip, at + 24)? as usize;
        let name_len = u16_at(zip, at + 28)?;
        let (extra, comment) = (u16_at(zip, at + 30)?, u16_at(zip, at + 32)?);
        let local = u32_at(zip, at + 42)? as usize;
        let name = zip.get(at + 46..at + 46 + name_len)?;

        if u32_at(zip, local)? != LOCAL {
            return None;
        }
        let data = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
        let bytes = zip.get(data..data.checked_add(len)?)?;
        if crc32(bytes) != crc {
            return None;
        }
        files.push((String::from_utf8(name.to_vec()).ok()?, bytes.to_vec()));
        at += 46 + name_len + extra + comment;
    }
    Some(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::devices::DeviceChoice;
    use crate::queue::Entry;
    use crate::stations::Station;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lama-backup-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn archives_round_trip_and_damage_is_noticed() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let files = vec![
            ("stan.json".to_owned(), b"{}".to_vec()),
            ("playlisty/01 Żółw.m3u8".to_owned(), vec![7; 5000]),
            ("pusty".to_owned(), Vec::new()),
        ];
        let zip = pack(&files);
        assert!(unpack(&zip).unwrap() == files);
        let mut bad = zip.clone();
        // Inside the second file.
        bad[1000] ^= 1;
        assert!(unpack(&bad).is_none());
        // Cut or scrambled anywhere: no files, and above all no panic.
        for n in 0..zip.len() {
            assert!(unpack(&zip[..n]).is_none());
            let mut bad = zip.clone();
            bad[n] ^= 0xFF;
            let _ = unpack(&bad);
        }
    }

    /// Windows itself must be able to open the archive.
    #[cfg(windows)]
    #[test]
    fn windows_reads_the_archive() {
        let dir = folder("tar");
        let zip = dir.join("a.zip");
        std::fs::write(&zip, pack(&[("a b.txt".to_owned(), b"tekst".to_vec())])).unwrap();
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
        let run = std::process::Command::new(tar)
            .args(["-xOf"])
            .arg(&zip)
            .output()
            .unwrap();
        assert_eq!(run.stdout, b"tekst", "{run:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_queue_and_playlists_come_back() {
        let (dir, lists) = (folder("data"), folder("lists"));
        let song = |n: &str| Entry::new(PathBuf::from(format!(r"D:\Muzyka\{n}.mp3")));
        let (kept, gone) = (lists.join("Rock 1.5.m3u8"), lists.join("Żółw.m3u8"));
        let away = lists.join("inny").join("Lista.m3u8");
        std::fs::create_dir_all(away.parent().unwrap()).unwrap();
        playlist::save(&kept, &[song("a")]).unwrap();
        playlist::save(&gone, &[song("b"), song("c")]).unwrap();
        playlist::save(&away, &[song("d")]).unwrap();
        let state = SavedState {
            volume: 0.25,
            playlists: vec![kept.clone(), gone.clone(), away.clone()],
            device: Some(DeviceChoice {
                id: "wasapi:nie ma takiego".into(),
                name: "Stare głośniki".into(),
            }),
            stations: vec![Station {
                name: Some("Radio Żółw".into()),
                address: "https://example.com/zolw".into(),
            }],
            ..SavedState::default()
        };
        persist::save_state(&dir, &state).unwrap();
        persist::save_queue(&dir, &[song("x"), song("y")]).unwrap();
        let zip = lists.join("kopia.zip");
        save(&dir, &zip).unwrap();

        // Life goes on: other settings, playlists changed, deleted, moved.
        persist::save_state(&dir, &SavedState::default()).unwrap();
        persist::save_queue(&dir, &[]).unwrap();
        playlist::save(&kept, &[song("a"), song("new")]).unwrap();
        std::fs::remove_file(&gone).unwrap();
        std::fs::remove_dir_all(away.parent().unwrap()).unwrap();

        restore(&dir, load(&zip).unwrap()).unwrap();
        let back = persist::load_state(&dir);
        assert_eq!(back.volume, 0.25);
        assert_eq!(back.device, None, "not on this computer");
        assert_eq!(back.stations, state.stations);
        let moved = dir.join("playlisty").join("Lista.m3u8");
        assert_eq!(back.playlists, [kept.clone(), gone.clone(), moved.clone()]);
        let paths = |p: &Path| -> Vec<PathBuf> {
            let entries = playlist::load(p).unwrap().entries;
            entries.into_iter().map(|e| e.path).collect()
        };
        assert_eq!(
            paths(&dir.join(QUEUE_FILE)),
            [song("x").path, song("y").path]
        );
        assert_eq!(paths(&kept).len(), 2, "the user's file is left alone");
        assert_eq!(paths(&gone), [song("b").path, song("c").path]);
        assert_eq!(paths(&moved), [song("d").path]);
        // What was there before can be brought back, too.
        let before = load(&dir.join(SAFETY_COPY)).unwrap();
        assert_eq!(before.state.volume, SavedState::default().volume);

        std::fs::write(&zip, "to nie jest zip").unwrap();
        assert_eq!(load(&zip).unwrap_err().kind(), ErrorKind::InvalidData);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&lists).ok();
    }
}
