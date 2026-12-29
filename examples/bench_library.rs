// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Library speed with tens of thousands of files (SPEC section 12).
//!
//! `cargo run --release --example bench_library -- <empty folder> [files]`
//!
//! Makes the files in the given folder (a few hundred real ones with their
//! own tags, the rest hard links to them, so they take little space; delete
//! the folder afterwards) and measures scans, start-up, typing and one change.
//! The files are in the system's cache, so a cold disk will be slower.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lama::library::{Library, LibraryConfig, Query, Scan, Snapshot, Sort, View};
use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::Tag;

const SOURCES: usize = 400;
const WORDS: [&str; 16] = [
    "Żółty", "Night", "Ocean", "Miasto", "Light", "Śnieg", "Fire", "Droga", "Moon", "Cień",
    "River", "Echo", "Lato", "Stone", "Głos", "Wind",
];

fn words(n: usize) -> String {
    let w = |k: usize| WORDS[(n / k) % WORDS.len()];
    format!("{} {} {}", w(1), w(16), w(7))
}

fn make_files(dir: &Path, count: usize) {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/t01.mp3");
    let sources: Vec<PathBuf> = (0..SOURCES)
        .map(|i| {
            let p = dir.join("zrodla").join(format!("{i}.mp3"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::copy(&sample, &p).unwrap();
            let mut tag = Tag::new(lofty::tag::TagType::Id3v2);
            tag.set_title(words(i * 31));
            tag.set_artist(format!("Artysta {}", words(i / 20)));
            tag.set_album(format!("Album {}", words(i / 10)));
            tag.save_to_path(&p, WriteOptions::default()).unwrap();
            p
        })
        .collect();
    for i in 0..count {
        let album = dir
            .join("muzyka")
            .join(format!("Artysta {:03}", i / 200))
            .join(format!("Album {:02}", i / 12 % 17));
        std::fs::create_dir_all(&album).unwrap();
        let p = album.join(format!("{i:05} {}.mp3", words(i)));
        std::fs::hard_link(&sources[i % SOURCES], p).unwrap();
    }
}

fn wait(lib: &Library, what: &str, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let s = lib.snapshot();
        if ready(&s) {
            println!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{what}: too slow"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("folder for the test files"));
    let count: usize = args.next().map_or(40_000, |n| n.parse().unwrap());
    let music = dir.join("muzyka");
    if !music.exists() {
        let start = Instant::now();
        make_files(&dir, count);
        println!(
            "({count} files made in {:.1} s)",
            start.elapsed().as_secs_f64()
        );
    }
    let data = dir.join("dane");
    std::fs::remove_dir_all(&data).ok();
    std::fs::create_dir_all(&data).unwrap();
    let config = LibraryConfig {
        roots: vec![music.clone()],
        min_secs: 0,
        ..LibraryConfig::default()
    };
    let start = |q: Query| Library::start(Some(data.clone()), config.clone(), q, || {}, || {});

    let lib = start(Query::default());
    wait(&lib, "first scan: all files listed", |s| {
        matches!(s.scan, Scan::Tagging { .. })
    });
    wait(&lib, "first scan: all tags read", |s| {
        s.scan == Scan::Idle && s.loaded
    });
    let t = Instant::now();
    drop(lib);
    println!("index saved: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    let size = std::fs::metadata(data.join("biblioteka.json"))
        .unwrap()
        .len();
    println!("index file: {:.1} MB", size as f64 / 1e6);

    let lib = start(Query::default());
    let s = wait(&lib, "start: list on screen", |s| s.loaded && s.shown > 0);
    println!("  tracks: {}", s.shown);
    wait(&lib, "start: checked against the disk", |s| {
        s.scan == Scan::Idle
    });

    let ask = |what: &str, q: Query| {
        lib.set_query(q.clone());
        let s = wait(&lib, what, |s| s.query == q);
        println!("  rows: {}", s.rows.len());
    };
    let q = |text: &str, view, sort| Query {
        text: text.into(),
        view,
        sort,
        ..Query::default()
    };
    ask("search \"z\"", q("z", View::Tracks, Sort::Title));
    ask(
        "search \"zolty ocean\"",
        q("zolty ocean", View::Tracks, Sort::Title),
    );
    ask("sort by artist", q("", View::Tracks, Sort::Artist));
    ask("sort by file name", q("", View::Tracks, Sort::FileName));
    ask("folders, closed", q("", View::Folders, Sort::Title));
    ask("folders, search \"o\"", q("o", View::Folders, Sort::Title));

    let new = music.join("nowy.mp3");
    std::fs::copy(dir.join("zrodla/7.mp3"), &new).unwrap();
    wait(&lib, "a new file shows up", |s| {
        s.tracks.len() == count + 1 && s.scan == Scan::Idle
    });
    std::fs::remove_file(&new).unwrap();
    wait(&lib, "a deleted file goes away", |s| {
        s.tracks.len() == count
    });
    std::fs::rename(music.join("Artysta 000"), music.join("Artysta X")).unwrap();
    wait(&lib, "a renamed folder (200 files)", |s| {
        s.tracks.len() == count
            && s.scan == Scan::Idle
            && s.tracks
                .iter()
                .any(|t| t.path.starts_with(music.join("Artysta X")))
    });
    std::fs::rename(music.join("Artysta X"), music.join("Artysta 000")).unwrap();
}
