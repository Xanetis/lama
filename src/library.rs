// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The music library (SPEC section 6): folders or whole drives chosen by the
//! user, scanned in the background into an index in the data folder.
//!
//! One thread (`lama-library`) owns the index and computes what the library
//! window shows (filtering, sorting, the folder tree), so the UI thread only
//! draws the rows of a ready snapshot. Scans run on a second thread
//! (`lama-scan`): first a quick walk (the list appears at once, file names
//! only), then tags and lengths for new and changed files only. Between
//! scans the folders are watched (`watch.rs`); a report starts a small scan
//! of just the paths it names.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::lang;
use crate::queue::Entry;
use crate::tags::{self, Tags};
use crate::watch::{Change, FolderWatch};

pub const INDEX_FILE: &str = "biblioteka.json";

/// Audio file extensions (library scans, dropped folders). Video containers
/// are left out (SPEC section 4: music only), but a video file dropped by
/// itself still plays its first audio track.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "wav", "ogg", "oga", "opus", "wma", "alac", "aif", "aiff", "aifc",
    "ape", "wv", "mpc", "ac3", "eac3", "dts", "mka", "mp2", "mpga", "caf", "tta",
];

/// Folder names never scanned (SPEC section 6: system folders), compared
/// without case. Names starting with `$` or `.` are skipped too.
const SKIPPED_DIRS: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "system volume information",
    "recovery",
    "perflogs",
    "msocache",
    "config.msi",
    "node_modules",
];

/// While a scan feeds the index, the view is rebuilt at most this often.
const REBUILD_EVERY: Duration = Duration::from_millis(400);
/// Files reported by the walk per message.
const WALK_BATCH: usize = 512;
/// Files whose tags are read per message.
const TAG_BATCH: usize = 32;

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
}

// --- Settings -------------------------------------------------------------------

/// What the user chose (saved in `stan.json`; the index itself is a cache).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryConfig {
    pub roots: Vec<PathBuf>,
    /// Folders inside the roots that are left out.
    pub excluded: Vec<PathBuf>,
    /// Shorter tracks are hidden (SPEC section 6: 30 s by default).
    pub min_secs: u32,
}

impl Default for LibraryConfig {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            excluded: Vec::new(),
            min_secs: 30,
        }
    }
}

impl LibraryConfig {
    /// Adds a folder. One inside an existing folder adds nothing; one that
    /// holds existing folders replaces them. Exclusions it lies in are lifted.
    pub fn add_root(&mut self, dir: PathBuf) -> bool {
        if self.roots.iter().any(|r| dir.starts_with(r)) {
            // Already covered; but if it was excluded, bring it back.
            let before = self.excluded.len();
            self.excluded.retain(|e| !dir.starts_with(e));
            return self.excluded.len() != before;
        }
        self.roots.retain(|r| !r.starts_with(&dir));
        self.excluded.retain(|e| !dir.starts_with(e));
        self.roots.push(dir);
        self.roots.sort();
        true
    }

    pub fn remove_root(&mut self, dir: &Path) {
        self.roots.retain(|r| r != dir);
        let roots = self.roots.clone();
        self.excluded
            .retain(|e| roots.iter().any(|r| e.starts_with(r)));
    }

    pub fn exclude(&mut self, dir: PathBuf) {
        if !self.is_excluded(&dir) {
            self.excluded.retain(|e| !e.starts_with(&dir));
            self.excluded.push(dir);
            self.excluded.sort();
        }
    }

    pub fn include(&mut self, dir: &Path) {
        self.excluded.retain(|e| e != dir);
    }

    pub fn is_excluded(&self, path: &Path) -> bool {
        self.excluded.iter().any(|e| path.starts_with(e))
    }

    fn holds(&self, path: &Path) -> bool {
        self.roots.iter().any(|r| path.starts_with(r)) && !self.is_excluded(path)
    }
}

// --- Tracks ---------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Track {
    pub path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<Duration>,
    /// The song's id at Suno, if the file comes from there.
    pub suno: Option<String>,
    /// Modification time (ms since 1970) and size: a change means the tags
    /// must be read again.
    pub modified: u64,
    pub size: u64,
    /// Tags have been read for this `modified` and `size`.
    pub tagged: bool,
    /// Neither lofty nor FFmpeg can read it: shown greyed out.
    pub unreadable: bool,
    /// Its drive or folder cannot be reached right now: shown greyed out.
    pub missing: bool,
    keys: Keys,
}

/// Folded (lower case, no diacritics) texts for searching and sorting.
#[derive(Clone, Debug, Default)]
struct Keys {
    title: String,
    artist: String,
    album: String,
    file: String,
    /// Folder-view order: folders before files, then by name.
    tree: String,
}

impl Track {
    pub fn new(path: PathBuf, modified: u64, size: u64) -> Self {
        let mut t = Self {
            path,
            title: None,
            artist: None,
            album: None,
            duration: None,
            suno: None,
            modified,
            size,
            tagged: false,
            unreadable: false,
            missing: false,
            keys: Keys::default(),
        };
        t.update_keys();
        t
    }

    fn set_tags(&mut self, tags: Option<Tags>) {
        self.tagged = true;
        self.unreadable = tags.is_none();
        let t = tags.unwrap_or_default();
        self.title = t.title;
        self.artist = t.artist;
        self.album = t.album;
        self.duration = t.duration;
        self.suno = t.suno;
        self.update_keys();
    }

    fn update_keys(&mut self) {
        let file = self
            .path
            .file_name()
            .map(|n| fold(&n.to_string_lossy()))
            .unwrap_or_default();
        let mut tree = String::new();
        if let Some(dir) = self.path.parent() {
            for c in dir.components() {
                tree.push_str(&fold(&c.as_os_str().to_string_lossy()));
                tree.push('\u{1}');
            }
        }
        // Higher than any character of a folder name: files come last.
        tree.push(char::MAX);
        tree.push_str(&file);
        self.keys = Keys {
            title: fold(&self.title.clone().unwrap_or_else(|| self.fallback_title())),
            artist: self.artist.as_deref().map(fold).unwrap_or_default(),
            album: self.album.as_deref().map(fold).unwrap_or_default(),
            file,
            tree,
        };
    }

    /// The file name without extension (SPEC section 4: never "unknown").
    pub fn fallback_title(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// "Artist – Title", or just the title.
    pub fn display_title(&self) -> String {
        let title = self.title.clone().unwrap_or_else(|| self.fallback_title());
        match &self.artist {
            Some(a) => format!("{a} – {title}"),
            None => title,
        }
    }

    pub fn greyed(&self) -> bool {
        self.missing || self.unreadable
    }

    /// A queue entry with the tags already known.
    pub fn to_entry(&self) -> Entry {
        let mut e = Entry::new(self.path.clone());
        e.title = self.title.clone();
        e.artist = self.artist.clone();
        e.duration = self.duration;
        e.unavailable = self.greyed();
        e
    }
}

/// Lower case without diacritics, so "zolw" finds "Żółw" (SPEC section 6).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'ą' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' => 'a',
            'ć' | 'ç' | 'č' | 'ĉ' | 'ċ' => 'c',
            'ď' | 'đ' => 'd',
            'ę' | 'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' | 'ė' => 'e',
            'ğ' | 'ĝ' | 'ģ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' | 'į' => 'i',
            'ķ' => 'k',
            'ł' | 'ľ' | 'ĺ' | 'ļ' => 'l',
            'ń' | 'ñ' | 'ň' | 'ņ' => 'n',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'ß' => {
                out.push_str("ss");
                continue;
            }
            'æ' => {
                out.push_str("ae");
                continue;
            }
            'œ' => {
                out.push_str("oe");
                continue;
            }
            other => other,
        };
        out.push(plain);
    }
    out
}

// --- What the window asks for and gets ------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum View {
    /// All tracks in one sorted list.
    #[default]
    Tracks,
    /// The folder tree (files by name).
    Folders,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Title,
    Artist,
    Album,
    FileName,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Title, Sort::Artist, Sort::Album, Sort::FileName];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Title => lang::t().sort_title,
            Sort::Artist => lang::t().sort_artist,
            Sort::Album => lang::t().sort_album,
            Sort::FileName => lang::t().sort_file,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Query {
    pub text: String,
    pub view: View,
    pub sort: Sort,
    /// Open folders in the folder view (all are open while searching).
    pub expanded: BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// Index into `Snapshot::tracks`.
    Track { index: u32, depth: u16 },
    Folder {
        path: PathBuf,
        depth: u16,
        /// Tracks inside, subfolders included (those passing the filter).
        count: u32,
        expanded: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scan {
    #[default]
    Idle,
    /// Looking for files; this many found so far.
    Walking { files: usize },
    /// Reading tags of new and changed files.
    Tagging { done: usize, total: usize },
}

/// A consistent picture for the window: rows index into `tracks`.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub tracks: Arc<Vec<Arc<Track>>>,
    pub rows: Arc<Vec<Row>>,
    /// What `rows` were computed for.
    pub query: Query,
    pub min_secs: u32,
    /// Tracks passing the filter.
    pub shown: usize,
    pub scan: Scan,
    /// The index file has been read (until then the list is empty anyway).
    pub loaded: bool,
}

/// Search terms and the length limit.
pub struct Filter {
    terms: Vec<String>,
    min: Duration,
}

impl Filter {
    pub fn new(text: &str, min_secs: u32) -> Self {
        Self {
            terms: fold(text).split_whitespace().map(str::to_owned).collect(),
            min: Duration::from_secs(min_secs.into()),
        }
    }

    pub fn searching(&self) -> bool {
        !self.terms.is_empty()
    }

    /// Every term found in the title, artist, album or file name.
    pub fn accepts(&self, t: &Track) -> bool {
        if t.duration.is_some_and(|d| d < self.min) {
            return false;
        }
        let k = &t.keys;
        self.terms.iter().all(|term| {
            k.title.contains(term.as_str())
                || k.artist.contains(term.as_str())
                || k.album.contains(term.as_str())
                || k.file.contains(term.as_str())
        })
    }
}

/// Tracks of the folder view that are selected themselves or lie in a
/// selected folder (closed ones and subfolders included) and pass the
/// filter, in the order of that view.
pub fn tracks_in_folders(snap: &Snapshot, selected: &HashSet<PathBuf>) -> Vec<Arc<Track>> {
    let filter = Filter::new(&snap.query.text, snap.min_secs);
    let mut out: Vec<Arc<Track>> = snap
        .tracks
        .iter()
        .filter(|t| t.path.ancestors().any(|a| selected.contains(a)) && filter.accepts(t))
        .cloned()
        .collect();
    out.sort_by(|a, b| a.keys.tree.cmp(&b.keys.tree));
    out
}

/// The rows of a view.
/// The user's own file of a Suno song; of several the newest.
pub fn suno_file(tracks: &[Arc<Track>], id: &str) -> Option<PathBuf> {
    let same = |t: &&Arc<Track>| t.suno.as_deref() == Some(id) && !t.greyed();
    let newest = tracks.iter().filter(same).max_by_key(|t| t.modified)?;
    Some(newest.path.clone())
}

fn build_rows(tracks: &[Arc<Track>], config: &LibraryConfig, query: &Query) -> (Vec<Row>, usize) {
    let filter = Filter::new(&query.text, config.min_secs);
    let mut shown: Vec<u32> = (0..tracks.len() as u32)
        .filter(|&i| filter.accepts(&tracks[i as usize]))
        .collect();
    let count = shown.len();
    let key = |i: &u32| &tracks[*i as usize].keys;
    match query.view {
        View::Tracks => {
            // Empty artist or album: at the end, not at the top.
            match query.sort {
                Sort::Title => shown.sort_by(|a, b| {
                    let (a, b) = (key(a), key(b));
                    (&a.title, &a.artist, &a.tree).cmp(&(&b.title, &b.artist, &b.tree))
                }),
                Sort::Artist => shown.sort_by(|a, b| {
                    let (a, b) = (key(a), key(b));
                    (a.artist.is_empty(), &a.artist, &a.album, &a.tree).cmp(&(
                        b.artist.is_empty(),
                        &b.artist,
                        &b.album,
                        &b.tree,
                    ))
                }),
                Sort::Album => shown.sort_by(|a, b| {
                    let (a, b) = (key(a), key(b));
                    (a.album.is_empty(), &a.album, &a.tree).cmp(&(
                        b.album.is_empty(),
                        &b.album,
                        &b.tree,
                    ))
                }),
                Sort::FileName => shown.sort_by(|a, b| {
                    let (a, b) = (key(a), key(b));
                    (&a.file, &a.tree).cmp(&(&b.file, &b.tree))
                }),
            }
            let rows = shown
                .into_iter()
                .map(|index| Row::Track { index, depth: 0 })
                .collect();
            (rows, count)
        }
        View::Folders => {
            shown.sort_by(|a, b| key(a).tree.cmp(&key(b).tree));
            let open_all = filter.searching();
            let mut rows = Vec::new();
            for root in &config.roots {
                let in_root: Vec<u32> = shown
                    .iter()
                    .copied()
                    .filter(|&i| tracks[i as usize].path.starts_with(root))
                    .collect();
                if in_root.is_empty() && open_all {
                    continue;
                }
                folder_tree(tracks, root, &in_root, &query.expanded, open_all, &mut rows);
            }
            (rows, count)
        }
    }
}

/// One root's subtree: a folder row for every folder on the way to each
/// track, rows inside closed folders left out. Tracks come sorted so that
/// every folder's content is contiguous.
fn folder_tree(
    tracks: &[Arc<Track>],
    root: &Path,
    shown: &[u32],
    expanded: &BTreeSet<PathBuf>,
    open_all: bool,
    rows: &mut Vec<Row>,
) {
    struct Open {
        path: PathBuf,
        /// Index of its row in `rows`, when it has one (all its parents open).
        row: Option<usize>,
        /// It and all its parents are open: its content is listed.
        listed: bool,
    }
    let is_open = |p: &Path| open_all || expanded.contains(p);
    let root_open = is_open(root);
    rows.push(Row::Folder {
        path: root.to_path_buf(),
        depth: 0,
        count: shown.len() as u32,
        expanded: root_open,
    });
    // Folders from the root down to the current track's folder.
    let mut stack: Vec<Open> = Vec::new();
    for &i in shown {
        let path = &tracks[i as usize].path;
        let Some(rel_dir) = path.parent().and_then(|d| d.strip_prefix(root).ok()) else {
            continue;
        };
        let parts: Vec<_> = rel_dir.components().collect();
        // Leave the folders this track is not in.
        let mut keep = 0;
        while keep < stack.len()
            && keep < parts.len()
            && stack[keep].path.file_name() == Some(parts[keep].as_os_str())
        {
            keep += 1;
        }
        stack.truncate(keep);
        // Enter the new ones.
        for part in &parts[keep..] {
            let parent_listed = stack.last().map_or(root_open, |o| o.listed);
            let parent_path = stack.last().map_or(root, |o| o.path.as_path());
            let folder = parent_path.join(part.as_os_str());
            let open = is_open(&folder);
            let row = parent_listed.then(|| {
                rows.push(Row::Folder {
                    path: folder.clone(),
                    depth: stack.len() as u16 + 1,
                    count: 0,
                    expanded: open,
                });
                rows.len() - 1
            });
            stack.push(Open {
                path: folder,
                row,
                listed: parent_listed && open,
            });
        }
        for o in &stack {
            if let Some(Row::Folder { count, .. }) = o.row.map(|r| &mut rows[r]) {
                *count += 1;
            }
        }
        if stack.last().map_or(root_open, |o| o.listed) {
            rows.push(Row::Track {
                index: i,
                depth: stack.len() as u16 + 1,
            });
        }
    }
}

// --- The index file -------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct StoredTrack {
    p: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    al: Option<String>,
    /// Length in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    d: Option<u64>,
    /// The song's id at Suno (since version 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    i: Option<String>,
    m: u64,
    s: u64,
    /// Tags still to be read.
    #[serde(default, skip_serializing_if = "is_false")]
    n: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    u: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    x: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Serialize, Deserialize, Default)]
struct IndexFile {
    version: u32,
    tracks: Vec<StoredTrack>,
}

const INDEX_VERSION: u32 = 2;

fn load_index(dir: &Path) -> Vec<Track> {
    let Ok(text) = std::fs::read_to_string(dir.join(INDEX_FILE)) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_str::<IndexFile>(&text) else {
        return Vec::new();
    };
    file.tracks
        .into_iter()
        .map(|s| {
            let mut t = Track::new(s.p, s.m, s.s);
            t.title = s.t;
            t.artist = s.a;
            t.album = s.al;
            t.duration = s.d.map(Duration::from_millis);
            t.suno = s.i;
            // An older index does not know which songs are from Suno: the
            // first scan reads the tags once more.
            t.tagged = !s.n && file.version >= INDEX_VERSION;
            t.unreadable = s.u;
            t.missing = s.x;
            t.update_keys();
            t
        })
        .collect()
}

fn save_index(dir: &Path, tracks: &[Arc<Track>]) -> std::io::Result<()> {
    let file = IndexFile {
        version: INDEX_VERSION,
        tracks: tracks
            .iter()
            .map(|t| StoredTrack {
                p: t.path.clone(),
                t: t.title.clone(),
                a: t.artist.clone(),
                al: t.album.clone(),
                d: t.duration.map(|d| d.as_millis() as u64),
                i: t.suno.clone(),
                m: t.modified,
                s: t.size,
                n: !t.tagged,
                u: t.unreadable,
                x: t.missing,
            })
            .collect(),
    };
    let json = serde_json::to_string(&file).map_err(std::io::Error::other)?;
    crate::persist::write_atomic(&dir.join(INDEX_FILE), json.as_bytes())
}

// --- The library thread ---------------------------------------------------------

enum Msg {
    Config(LibraryConfig),
    Query(Query),
    Rescan,
    /// From the scanner (tagged with its scan number).
    Found(u64, Vec<(PathBuf, u64, u64)>),
    Walked(u64, Walked),
    Tagged(u64, Vec<(PathBuf, Option<Tags>)>),
    Done(u64),
    /// From the folder watch.
    Changed(Change),
    Quit,
}

/// What a finished walk knows.
struct Walked {
    /// Looked through: a known file below, not seen, is gone.
    looked: Below,
    /// Could not be read (drive or folder unreachable).
    unreachable: Below,
    /// Files that need their tags read.
    to_tag: usize,
}

/// A set of paths standing for everything below them.
#[derive(Default)]
struct Below(HashSet<PathBuf>);

impl Below {
    fn holds(&self, path: &Path) -> bool {
        !self.0.is_empty() && path.ancestors().any(|a| self.0.contains(a))
    }
}

/// The window's handle on the library thread.
pub struct Library {
    tx: Sender<Msg>,
    shared: Arc<Mutex<Snapshot>>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Waits until the index is saved: a scan cut short keeps what it has read.
impl Drop for Library {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Library {
    /// Starts the library thread: reads the index from `dir`, then scans.
    /// `wake` is called whenever there is a new snapshot, `disk_changed` when
    /// something happened in a library folder.
    pub fn start(
        dir: Option<PathBuf>,
        config: LibraryConfig,
        query: Query,
        wake: impl Fn() + Send + 'static,
        disk_changed: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Snapshot {
            query: query.clone(),
            min_secs: config.min_secs,
            ..Snapshot::default()
        }));
        let changes = tx.clone();
        let worker = Worker {
            watch: FolderWatch::start(config.clone(), move |c| {
                disk_changed();
                let _ = changes.send(Msg::Changed(c));
            }),
            dir,
            config,
            query,
            tracks: Vec::new(),
            by_path: HashMap::new(),
            seen: HashSet::new(),
            scan: Scan::Idle,
            scanning: false,
            quiet: false,
            waiting: HashSet::new(),
            folders: None,
            scan_no: 0,
            current_scan: Arc::new(AtomicU64::new(0)),
            published: Arc::new(Vec::new()),
            tracks_changed: true,
            rows_dirty: true,
            urgent: true,
            index_dirty: false,
            last_build: Instant::now(),
            shared: shared.clone(),
            tx: tx.clone(),
            wake: Box::new(wake),
        };
        let thread = thread::Builder::new()
            .name("lama-library".into())
            .spawn(move || worker.run(rx))
            .expect("library thread");
        Self {
            tx,
            shared,
            thread: Some(thread),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.shared.lock().unwrap().clone()
    }

    pub fn set_query(&self, query: Query) {
        let _ = self.tx.send(Msg::Query(query));
    }

    pub fn set_config(&self, config: LibraryConfig) {
        let _ = self.tx.send(Msg::Config(config));
    }

    pub fn rescan(&self) {
        let _ = self.tx.send(Msg::Rescan);
    }
}

struct Worker {
    watch: FolderWatch,
    dir: Option<PathBuf>,
    config: LibraryConfig,
    query: Query,
    tracks: Vec<Arc<Track>>,
    by_path: HashMap<PathBuf, usize>,
    /// Files the current scan's walk has found.
    seen: HashSet<PathBuf>,
    /// What the window shows; `scanning` is the truth.
    scan: Scan,
    scanning: bool,
    /// The current scan only looks at reported changes: nothing to show
    /// unless there are tags to read.
    quiet: bool,
    /// Changed paths waiting for the current scan to end.
    waiting: HashSet<PathBuf>,
    /// Folders with tracks below them, computed when needed.
    folders: Option<HashSet<PathBuf>>,
    scan_no: u64,
    /// The scan that should go on; older ones stop.
    current_scan: Arc<AtomicU64>,
    published: Arc<Vec<Arc<Track>>>,
    tracks_changed: bool,
    rows_dirty: bool,
    /// Rebuild right away (the user is waiting), not on the next tick.
    urgent: bool,
    index_dirty: bool,
    last_build: Instant,
    shared: Arc<Mutex<Snapshot>>,
    tx: Sender<Msg>,
    wake: Box<dyn Fn() + Send>,
}

impl Worker {
    fn run(mut self, rx: Receiver<Msg>) {
        if let Some(dir) = &self.dir {
            self.tracks = load_index(dir).into_iter().map(Arc::new).collect();
            self.reindex();
        }
        self.publish();
        self.start_scan();
        loop {
            let msg = if self.rows_dirty {
                let wait = REBUILD_EVERY.saturating_sub(self.last_build.elapsed());
                match rx.recv_timeout(wait) {
                    Ok(Msg::Quit) => break,
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(Msg::Quit) => break,
                    Ok(m) => Some(m),
                    Err(_) => break,
                }
            };
            if let Some(m) = msg {
                self.handle(m);
            }
            if self.rows_dirty && (self.urgent || self.last_build.elapsed() >= REBUILD_EVERY) {
                self.publish();
            }
            if self.index_dirty && !self.scanning {
                self.save();
            }
        }
        // The app is closing: stop the scanner, keep what is known.
        self.current_scan.store(u64::MAX, Ordering::Relaxed);
        if self.index_dirty {
            self.save();
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Config(config) => {
                if config == self.config {
                    return;
                }
                let rescan =
                    config.roots != self.config.roots || config.excluded != self.config.excluded;
                self.config = config;
                if rescan {
                    // Gone at once from the list; a fresh scan finds what is new.
                    let before = self.tracks.len();
                    let config = self.config.clone();
                    self.tracks.retain(|t| config.holds(&t.path));
                    if self.tracks.len() != before {
                        self.reindex();
                        self.content_changed();
                    }
                    self.watch.set_config(self.config.clone());
                    self.start_scan();
                }
                self.rows_dirty = true;
                self.urgent = true;
            }
            Msg::Query(q) => {
                if q != self.query {
                    self.query = q;
                    self.rows_dirty = true;
                    self.urgent = true;
                }
            }
            Msg::Rescan => self.start_scan(),
            Msg::Found(no, files) if no == self.scan_no => {
                let n = files.len();
                let mut news = false;
                for (path, modified, size) in files {
                    match self.by_path.get(&path) {
                        Some(&i) => {
                            let t = &self.tracks[i];
                            let changed = t.modified != modified || t.size != size;
                            if changed || t.missing {
                                news = true;
                                let t = Arc::make_mut(&mut self.tracks[i]);
                                t.missing = false;
                                if changed {
                                    t.modified = modified;
                                    t.size = size;
                                    t.tagged = false;
                                }
                            }
                        }
                        None => {
                            news = true;
                            self.by_path.insert(path.clone(), self.tracks.len());
                            self.tracks
                                .push(Arc::new(Track::new(path.clone(), modified, size)));
                        }
                    }
                    self.seen.insert(path);
                }
                if news {
                    self.content_changed();
                }
                if let Scan::Walking { files } = &mut self.scan {
                    *files += n;
                    if !news {
                        self.publish_scan();
                    }
                }
            }
            Msg::Walked(no, walked) if no == self.scan_no => {
                // Gone from a folder that could be read: deleted (the queue
                // keeps its own greyed entry). Folder or drive unreachable:
                // kept, greyed, until it is back.
                let seen = std::mem::take(&mut self.seen);
                let gone = |t: &Track| {
                    !seen.contains(&t.path)
                        && walked.looked.holds(&t.path)
                        && !walked.unreachable.holds(&t.path)
                };
                let before = self.tracks.len();
                self.tracks.retain(|t| !gone(t));
                let mut changed = self.tracks.len() != before;
                if changed {
                    self.reindex();
                }
                for t in &mut self.tracks {
                    if !t.missing && !seen.contains(&t.path) && walked.unreachable.holds(&t.path) {
                        Arc::make_mut(t).missing = true;
                        changed = true;
                    }
                }
                if changed {
                    self.content_changed();
                }
                if !self.quiet || walked.to_tag > 0 {
                    self.scan = Scan::Tagging {
                        done: 0,
                        total: walked.to_tag,
                    };
                    self.publish_scan();
                }
            }
            Msg::Tagged(no, items) if no == self.scan_no => {
                let n = items.len();
                for (path, tags) in items {
                    if let Some(&i) = self.by_path.get(&path) {
                        Arc::make_mut(&mut self.tracks[i]).set_tags(tags);
                    }
                }
                if let Scan::Tagging { done, .. } = &mut self.scan {
                    *done += n;
                }
                self.content_changed();
            }
            Msg::Done(no) if no == self.scan_no => {
                self.scan = Scan::Idle;
                self.scanning = false;
                if self.rows_dirty {
                    self.urgent = true;
                } else {
                    self.publish_scan();
                }
                self.scan_waiting();
            }
            Msg::Changed(Change::Everything) => {
                if self.scanning && !self.quiet {
                    // Part of it may already be behind the running walk.
                    self.waiting.extend(self.config.roots.iter().cloned());
                } else {
                    self.start_scan();
                }
            }
            Msg::Changed(Change::Paths { touched, gone }) => {
                self.waiting.extend(touched);
                // Of what disappeared, only tracks and their folders matter.
                for p in gone {
                    if self.by_path.contains_key(&p) || self.is_folder(&p) {
                        self.waiting.insert(p);
                    }
                }
                if !self.scanning {
                    self.scan_waiting();
                }
            }
            // Handled in `run`.
            Msg::Quit => {}
            // Messages from a scan that has been replaced.
            Msg::Found(..) | Msg::Walked(..) | Msg::Tagged(..) | Msg::Done(..) => {}
        }
    }

    fn reindex(&mut self) {
        self.by_path = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i))
            .collect();
    }

    /// Whether some track lies below `path`.
    fn is_folder(&mut self, path: &Path) -> bool {
        let tracks = &self.tracks;
        self.folders
            .get_or_insert_with(|| {
                let mut folders = HashSet::new();
                for t in tracks {
                    for dir in t.path.ancestors().skip(1) {
                        // A known folder's parents are known too.
                        if folders.contains(dir) {
                            break;
                        }
                        folders.insert(dir.to_path_buf());
                    }
                }
                folders
            })
            .contains(path)
    }

    /// The tracks changed: the window and the index file need to know.
    fn content_changed(&mut self) {
        self.folders = None;
        self.tracks_changed = true;
        self.rows_dirty = true;
        self.index_dirty = true;
    }

    /// Looks through all library folders.
    fn start_scan(&mut self) {
        self.waiting.clear();
        self.quiet = false;
        self.scan = Scan::Walking { files: 0 };
        self.publish_scan();
        let known = self
            .tracks
            .iter()
            .filter(|t| t.tagged)
            .map(|t| (t.path.clone(), (t.modified, t.size)))
            .collect();
        self.scan_paths(self.config.roots.clone(), known);
    }

    /// Looks at the changes that came in, if any.
    fn scan_waiting(&mut self) {
        if self.waiting.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.waiting);
        // One that lies in another is looked at with it.
        let below = Below(paths);
        let paths: Vec<PathBuf> = below
            .0
            .iter()
            .filter(|p| !p.ancestors().skip(1).any(|a| below.0.contains(a)))
            .cloned()
            .collect();
        self.quiet = true;
        // Unreadable files get another chance: maybe they were still being
        // written the last time.
        let known = self
            .tracks
            .iter()
            .filter(|t| t.tagged && !t.unreadable && below.holds(&t.path))
            .map(|t| (t.path.clone(), (t.modified, t.size)))
            .collect();
        self.scan_paths(paths, known);
    }

    fn scan_paths(&mut self, paths: Vec<PathBuf>, known: HashMap<PathBuf, (u64, u64)>) {
        self.scan_no += 1;
        self.current_scan.store(self.scan_no, Ordering::Relaxed);
        self.seen.clear();
        self.scanning = true;
        let job = ScanJob {
            no: self.scan_no,
            current: self.current_scan.clone(),
            paths,
            config: self.config.clone(),
            known,
            tx: self.tx.clone(),
        };
        let _ = thread::Builder::new()
            .name("lama-scan".into())
            .spawn(move || job.run());
    }

    /// New rows for the window.
    fn publish(&mut self) {
        if self.tracks_changed {
            self.published = Arc::new(self.tracks.clone());
            self.tracks_changed = false;
        }
        let (rows, shown) = build_rows(&self.published, &self.config, &self.query);
        *self.shared.lock().unwrap() = Snapshot {
            tracks: self.published.clone(),
            rows: Arc::new(rows),
            query: self.query.clone(),
            min_secs: self.config.min_secs,
            shown,
            scan: self.scan,
            loaded: true,
        };
        self.rows_dirty = false;
        self.urgent = false;
        self.last_build = Instant::now();
        (self.wake)();
    }

    /// Only the scan progress changed.
    fn publish_scan(&self) {
        self.shared.lock().unwrap().scan = self.scan;
        (self.wake)();
    }

    fn save(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = save_index(dir, &self.tracks);
        }
        self.index_dirty = false;
    }
}

// --- The scanner ----------------------------------------------------------------

struct ScanJob {
    no: u64,
    current: Arc<AtomicU64>,
    /// Library folders, or files and folders inside them.
    paths: Vec<PathBuf>,
    config: LibraryConfig,
    /// Files whose tags are known: path → (modified, size).
    known: HashMap<PathBuf, (u64, u64)>,
    tx: Sender<Msg>,
}

/// What a walk has gathered so far.
#[derive(Default)]
struct Walk {
    dirs: Vec<PathBuf>,
    batch: Vec<(PathBuf, u64, u64)>,
    to_tag: Vec<PathBuf>,
    looked: Below,
    unreachable: Below,
}

impl ScanJob {
    fn alive(&self) -> bool {
        self.current.load(Ordering::Relaxed) == self.no
    }

    fn run(self) {
        let mut walk = Walk::default();
        // Files and folders inside a library folder are found through their
        // parent's listing: it gives the name as it is on disk (a rename may
        // change only the case) with the time and size at once.
        let mut by_parent: HashMap<PathBuf, HashSet<OsString>> = HashMap::new();
        let mut roots_up: HashMap<&PathBuf, bool> = HashMap::new();
        for path in &self.paths {
            let Some(root) = self.config.roots.iter().find(|r| path.starts_with(r)) else {
                continue;
            };
            if !*roots_up.entry(root).or_insert_with(|| root.is_dir()) {
                walk.unreachable.0.insert(root.clone());
            } else if path == root {
                walk.looked.0.insert(root.clone());
                walk.dirs.push(root.clone());
            } else if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                walk.looked.0.insert(path.clone());
                by_parent
                    .entry(dir.to_path_buf())
                    .or_default()
                    .insert(name.to_owned());
            }
        }
        for (dir, names) in &by_parent {
            self.list(dir, Some(names), &mut walk);
        }
        while let Some(dir) = walk.dirs.pop() {
            if !self.alive() {
                return;
            }
            self.list(&dir, None, &mut walk);
        }
        let _ = self.tx.send(Msg::Found(self.no, walk.batch));
        let _ = self.tx.send(Msg::Walked(
            self.no,
            Walked {
                looked: walk.looked,
                unreachable: walk.unreachable,
                to_tag: walk.to_tag.len(),
            },
        ));
        for chunk in walk.to_tag.chunks(TAG_BATCH) {
            if !self.alive() {
                return;
            }
            let items = chunk.iter().map(|p| (p.clone(), tags::read(p))).collect();
            let _ = self.tx.send(Msg::Tagged(self.no, items));
        }
        let _ = self.tx.send(Msg::Done(self.no));
    }

    /// One folder: reports its audio files, queues its subfolders. With
    /// `only`, just the entries of these names.
    fn list(&self, dir: &Path, only: Option<&HashSet<OsString>>, walk: &mut Walk) {
        let read = match std::fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) => {
                // Not there any more: its tracks are gone. Any other error
                // says nothing about them.
                if e.kind() != std::io::ErrorKind::NotFound {
                    walk.unreachable.0.insert(dir.to_path_buf());
                }
                return;
            }
        };
        for entry in read.flatten() {
            if only.is_some_and(|names| !names.contains(&entry.file_name())) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // Links and junctions could lead in circles or out of the root.
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if !skipped_dir(&entry.file_name().to_string_lossy())
                    && !self.config.is_excluded(&path)
                {
                    walk.dirs.push(path);
                }
                continue;
            }
            if !is_audio(&path) {
                continue;
            }
            // On Windows this comes with the directory listing.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let modified = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            let size = meta.len();
            if self.known.get(&path) != Some(&(modified, size)) {
                walk.to_tag.push(path.clone());
            }
            walk.batch.push((path, modified, size));
            if walk.batch.len() >= WALK_BATCH {
                let _ = self
                    .tx
                    .send(Msg::Found(self.no, std::mem::take(&mut walk.batch)));
            }
        }
    }
}

pub(crate) fn skipped_dir(name: &str) -> bool {
    name.starts_with('$')
        || name.starts_with('.')
        || SKIPPED_DIRS.iter().any(|s| s.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, title: Option<&str>, artist: Option<&str>, secs: u64) -> Arc<Track> {
        let mut t = Track::new(PathBuf::from(path), 0, 0);
        t.set_tags(Some(Tags {
            title: title.map(str::to_owned),
            artist: artist.map(str::to_owned),
            album: None,
            duration: Some(Duration::from_secs(secs)),
            suno: None,
        }));
        Arc::new(t)
    }

    fn config(roots: &[&str]) -> LibraryConfig {
        LibraryConfig {
            roots: roots.iter().map(PathBuf::from).collect(),
            ..LibraryConfig::default()
        }
    }

    fn titles(tracks: &[Arc<Track>], rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Track { index, depth } => {
                    format!("{depth}:{}", tracks[*index as usize].display_title())
                }
                Row::Folder {
                    path,
                    depth,
                    count,
                    expanded,
                } => format!(
                    "{depth}:[{}{}] {count}",
                    if *expanded { "-" } else { "+" },
                    path.file_name()
                        .map_or(path.to_string_lossy(), |n| n.to_string_lossy())
                ),
            })
            .collect()
    }

    #[test]
    fn folding_ignores_case_and_polish_letters() {
        assert_eq!(fold("Żółw ĄĆĘŁŃÓŚŹŻ"), "zolw acelnoszz");
        assert_eq!(fold("Straße Ærø"), "strasse aero");
        let f = Filter::new("zolw", 0);
        assert!(f.accepts(&track(r"D:\m\a.mp3", Some("Mały Żółw"), None, 100)));
        assert!(!f.accepts(&track(r"D:\m\b.mp3", Some("Kot"), None, 100)));
    }

    #[test]
    fn every_search_term_must_match_somewhere() {
        let t = track(r"D:\m\nagranie.flac", Some("Lato"), Some("Vivaldi"), 100);
        assert!(Filter::new("vival lato", 0).accepts(&t));
        assert!(Filter::new("NAGRANIE", 0).accepts(&t));
        assert!(!Filter::new("vivaldi zima", 0).accepts(&t));
    }

    #[test]
    fn short_tracks_are_hidden_unknown_lengths_are_not() {
        let f = Filter::new("", 30);
        assert!(!f.accepts(&track(r"D:\m\a.wav", None, None, 5)));
        assert!(f.accepts(&track(r"D:\m\b.wav", None, None, 30)));
        assert!(f.accepts(&Arc::new(Track::new(PathBuf::from(r"D:\m\c.wav"), 0, 0))));
    }

    #[test]
    fn sorting_puts_missing_artists_last() {
        let tracks = vec![
            track(r"D:\m\1.mp3", Some("B"), None, 100),
            track(r"D:\m\2.mp3", Some("A"), Some("Zespół"), 100),
            track(r"D:\m\3.mp3", Some("C"), Some("Abba"), 100),
        ];
        let mut q = Query {
            sort: Sort::Artist,
            ..Query::default()
        };
        let (rows, n) = build_rows(&tracks, &config(&[r"D:\m"]), &q);
        assert_eq!(n, 3);
        assert_eq!(
            titles(&tracks, &rows),
            ["0:Abba – C", "0:Zespół – A", "0:B"]
        );
        q.sort = Sort::Title;
        let (rows, _) = build_rows(&tracks, &config(&[r"D:\m"]), &q);
        assert_eq!(
            titles(&tracks, &rows),
            ["0:Zespół – A", "0:B", "0:Abba – C"]
        );
    }

    #[test]
    fn folder_view_lists_folders_first_and_hides_closed_ones() {
        let tracks = vec![
            track(r"D:\m\z.mp3", Some("Z"), None, 100),
            track(r"D:\m\Rock\b.mp3", Some("B"), None, 100),
            track(r"D:\m\Rock\Live\c.mp3", Some("C"), None, 100),
            track(r"D:\m\Jazz\a.mp3", Some("A"), None, 100),
        ];
        let cfg = config(&[r"D:\m"]);
        let mut q = Query {
            view: View::Folders,
            ..Query::default()
        };
        let (rows, _) = build_rows(&tracks, &cfg, &q);
        assert_eq!(titles(&tracks, &rows), ["0:[+m] 4"]);

        q.expanded.insert(PathBuf::from(r"D:\m"));
        q.expanded.insert(PathBuf::from(r"D:\m\Rock"));
        let (rows, _) = build_rows(&tracks, &cfg, &q);
        assert_eq!(
            titles(&tracks, &rows),
            [
                "0:[-m] 4",
                "1:[+Jazz] 1",
                "1:[-Rock] 2",
                "2:[+Live] 1",
                "2:B",
                "1:Z",
            ]
        );

        // Searching opens every folder on the way to a match.
        q.expanded.clear();
        q.text = "c".into();
        let (rows, n) = build_rows(&tracks, &cfg, &q);
        assert_eq!(n, 1);
        assert_eq!(
            titles(&tracks, &rows),
            ["0:[-m] 1", "1:[-Rock] 1", "2:[-Live] 1", "3:C"]
        );
    }

    #[test]
    fn selected_folders_give_each_track_once() {
        let snap = Snapshot {
            tracks: Arc::new(vec![
                track(r"D:\m\z.mp3", Some("Z"), None, 100),
                track(r"D:\m\Rock\Live\c.mp3", Some("C"), None, 100),
                track(r"D:\m\Rock\b.mp3", Some("B"), None, 100),
                track(r"D:\m\Rock\short.mp3", Some("S"), None, 5),
                track(r"D:\m\Jazz\a.mp3", Some("A"), None, 100),
            ]),
            min_secs: 30,
            ..Snapshot::default()
        };
        let pick = |paths: &[&str]| -> Vec<String> {
            let selected = paths.iter().map(PathBuf::from).collect();
            tracks_in_folders(&snap, &selected)
                .iter()
                .map(|t| t.display_title())
                .collect()
        };
        // A folder, one inside it and a track inside both.
        assert_eq!(
            pick(&[r"D:\m\Rock", r"D:\m\Rock\Live", r"D:\m\Rock\b.mp3"]),
            ["C", "B"]
        );
        assert_eq!(pick(&[r"D:\m\z.mp3", r"D:\m\Jazz"]), ["A", "Z"]);
        assert!(pick(&[]).is_empty());
    }

    #[test]
    fn roots_inside_roots_are_not_added_twice() {
        let mut c = LibraryConfig::default();
        assert!(c.add_root(PathBuf::from(r"D:\Muzyka\Rock")));
        assert!(!c.add_root(PathBuf::from(r"D:\Muzyka\Rock\Live")));
        assert!(c.add_root(PathBuf::from(r"D:\Muzyka")));
        assert_eq!(c.roots, [PathBuf::from(r"D:\Muzyka")]);
        c.exclude(PathBuf::from(r"D:\Muzyka\Sample"));
        assert!(c.is_excluded(Path::new(r"D:\Muzyka\Sample\kick.wav")));
        // Adding an excluded folder again brings it back.
        assert!(c.add_root(PathBuf::from(r"D:\Muzyka\Sample")));
        assert!(c.excluded.is_empty());
        c.exclude(PathBuf::from(r"D:\Muzyka\Sample"));
        c.remove_root(Path::new(r"D:\Muzyka"));
        assert!(c.roots.is_empty() && c.excluded.is_empty());
    }

    #[test]
    fn the_newest_file_of_a_suno_song_is_taken() {
        let file = |path: &str, suno: Option<&str>, modified, missing| {
            let mut t = Track::new(path.into(), modified, 1);
            t.suno = suno.map(str::to_owned);
            t.missing = missing;
            Arc::new(t)
        };
        let tracks = [
            file("old.mp3", Some("a"), 1, false),
            file("final.wav", Some("a"), 2, false),
            file("unplugged.wav", Some("a"), 3, true),
            file("other.mp3", Some("b"), 4, false),
            file("own.mp3", None, 5, false),
        ];
        assert_eq!(suno_file(&tracks, "a"), Some("final.wav".into()));
        assert_eq!(suno_file(&tracks, "c"), None);
    }

    #[test]
    fn index_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("lama-lib-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut t = (*track(r"D:\m\Żółw.flac", Some("Żółw"), Some("Ktoś"), 61)).clone();
        t.missing = true;
        t.suno = Some("abc".into());
        let tracks = vec![
            Arc::new(t),
            Arc::new(Track::new(PathBuf::from(r"D:\m\x.mp3"), 5, 6)),
        ];
        save_index(&dir, &tracks).unwrap();
        let back = load_index(&dir);
        // Written by a Lama that did not look for Suno's ids yet.
        let file = dir.join(INDEX_FILE);
        let old = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, old.replace("\"version\":2", "\"version\":1")).unwrap();
        let older = load_index(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(older.len() == 2 && older.iter().all(|t| !t.tagged));
        assert_eq!(older[0].title.as_deref(), Some("Żółw"));
        assert_eq!(back[0].suno.as_deref(), Some("abc"));
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].title.as_deref(), Some("Żółw"));
        assert_eq!(back[0].duration, Some(Duration::from_secs(61)));
        assert!(back[0].missing && back[0].tagged);
        assert!(!back[1].tagged && back[1].modified == 5 && back[1].size == 6);
    }

    #[test]
    fn scan_finds_new_files_and_drops_deleted_ones() {
        let root = std::env::temp_dir().join(format!("lama-scan-test-{}", std::process::id()));
        let sub = root.join("Album");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(root.join("$RECYCLE.BIN")).unwrap();
        std::fs::write(sub.join("a.mp3"), b"not really audio").unwrap();
        std::fs::write(root.join("b.flac"), b"nor this").unwrap();
        std::fs::write(root.join("notes.txt"), b"text").unwrap();
        std::fs::write(root.join("$RECYCLE.BIN").join("c.mp3"), b"x").unwrap();

        let (tx, rx) = mpsc::channel();
        let wait = |rx: &Receiver<()>| rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let config = LibraryConfig {
            roots: vec![root.clone()],
            ..LibraryConfig::default()
        };
        let lib = Library::start(
            None,
            config,
            Query::default(),
            move || {
                let _ = tx.send(());
            },
            || {},
        );
        let done = |lib: &Library, expected: usize| {
            for _ in 0..1000 {
                let s = lib.snapshot();
                if s.scan == Scan::Idle && s.loaded && s.tracks.len() == expected {
                    return s;
                }
                wait(&rx);
            }
            panic!("scan did not finish");
        };
        let s = done(&lib, 2);
        let mut names: Vec<String> = s
            .tracks
            .iter()
            .map(|t| t.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["a.mp3", "b.flac"]);
        // Not audio after all: kept, greyed out.
        assert!(s.tracks.iter().all(|t| t.unreadable && t.tagged));

        std::fs::remove_file(root.join("b.flac")).unwrap();
        lib.rescan();
        let s = done(&lib, 1);
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(s.tracks.len(), 1);
        assert!(s.tracks[0].path.ends_with("a.mp3"));
    }

    /// A library on a fresh folder in the temp directory, with a list of
    /// file names (relative, `/`) as the window would show them.
    struct Live {
        root: PathBuf,
        lib: Option<Library>,
        rx: Receiver<()>,
    }

    impl Live {
        fn new(name: &str, files: &[&str]) -> Self {
            let root = std::env::temp_dir().join(format!("lama-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(&root).unwrap();
            let (tx, rx) = mpsc::channel();
            let config = LibraryConfig {
                roots: vec![root.clone()],
                ..LibraryConfig::default()
            };
            let mut live = Self {
                root,
                lib: None,
                rx,
            };
            for f in files {
                live.write(f);
            }
            let lib = Library::start(
                None,
                config,
                Query::default(),
                move || {
                    let _ = tx.send(());
                },
                || {},
            );
            live.lib = Some(lib);
            live.expect(files);
            live
        }

        fn write(&self, file: &str) {
            let path = self.root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"not really audio").unwrap();
        }

        fn rename(&self, from: &str, to: &str) {
            std::fs::rename(self.root.join(from), self.root.join(to)).unwrap();
        }

        /// Waits for exactly these files (greyed ones marked with `?`).
        fn expect(&self, files: &[&str]) {
            let mut want: Vec<String> = files.iter().map(|f| f.to_string()).collect();
            want.sort();
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let s = self.lib.as_ref().unwrap().snapshot();
                let mut have: Vec<String> = s
                    .tracks
                    .iter()
                    .map(|t| {
                        let rel = t.path.strip_prefix(&self.root).unwrap();
                        let mark = if t.missing { "?" } else { "" };
                        rel.to_string_lossy().replace('\\', "/") + mark
                    })
                    .collect();
                have.sort();
                if have == want && s.loaded && s.scan == Scan::Idle {
                    return;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "have {have:?}, want {want:?}");
                let _ = self.rx.recv_timeout(left.min(Duration::from_millis(500)));
            }
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            self.lib.take();
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    #[test]
    fn files_that_come_go_and_change_names_are_noticed() {
        let l = Live::new("watch-files", &["a.mp3"]);
        l.write("b.mp3");
        l.write("notes.txt");
        l.expect(&["a.mp3", "b.mp3"]);
        l.rename("b.mp3", "c.mp3");
        l.expect(&["a.mp3", "c.mp3"]);
        // Only the case changes: still one track.
        l.rename("c.mp3", "C.mp3");
        l.expect(&["C.mp3", "a.mp3"]);
        std::fs::remove_file(l.root.join("a.mp3")).unwrap();
        l.expect(&["C.mp3"]);
    }

    #[test]
    fn whole_folders_that_come_and_go_are_noticed() {
        let l = Live::new(
            "watch-folders",
            &["Album/1.mp3", "Album/CD 2/2.mp3", "x.mp3"],
        );
        l.rename("Album", "Album vol. 1");
        l.expect(&["Album vol. 1/1.mp3", "Album vol. 1/CD 2/2.mp3", "x.mp3"]);
        // Moved in from outside: Windows reports only the folder.
        let outside = l.root.with_extension("outside");
        std::fs::create_dir_all(outside.join("Live")).unwrap();
        std::fs::write(outside.join("Live").join("3.mp3"), b"x").unwrap();
        std::fs::rename(&outside, l.root.join("New")).unwrap();
        l.expect(&[
            "Album vol. 1/1.mp3",
            "Album vol. 1/CD 2/2.mp3",
            "New/Live/3.mp3",
            "x.mp3",
        ]);
        std::fs::remove_dir_all(l.root.join("Album vol. 1")).unwrap();
        l.expect(&["New/Live/3.mp3", "x.mp3"]);
    }

    #[test]
    fn a_library_folder_that_vanishes_is_greyed_and_comes_back() {
        let l = Live::new("watch-root", &["a.mp3", "Album/b.mp3"]);
        std::fs::remove_dir_all(&l.root).unwrap();
        l.expect(&["Album/b.mp3?", "a.mp3?"]);
        l.write("a.mp3");
        // The folder is back without one of its files: that one is gone.
        l.expect(&["a.mp3"]);
        // And it is watched again.
        l.write("c.mp3");
        l.expect(&["a.mp3", "c.mp3"]);
    }

    #[test]
    fn tags_already_read_are_saved_when_the_app_closes() {
        let l = Live::new("watch-close", &["a.mp3"]);
        let data = l.root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let lib = Library::start(
            Some(data.clone()),
            LibraryConfig {
                roots: vec![l.root.clone()],
                ..LibraryConfig::default()
            },
            Query::default(),
            || {},
            || {},
        );
        while lib.snapshot().tracks.is_empty() {
            thread::sleep(Duration::from_millis(5));
        }
        drop(lib);
        assert_eq!(load_index(&data).len(), 1);
    }
}
