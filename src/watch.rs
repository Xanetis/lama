// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Watching the library folders (SPEC section 6): new, changed, moved and
//! deleted files show up without "scan again".
//!
//! The `lama-watch` thread sleeps until Windows reports something, gathers
//! reports until they settle (copying an album makes hundreds) and passes on
//! the affected paths. It decides nothing about tracks: the library looks at
//! those paths on disk.
//!
//! Watching keeps the folder open, which would block "Safely remove
//! hardware", so folders on USB drives are not watched: only whether the
//! drive is there is checked. The same slow check waits for folders that
//! cannot be reached right now.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::library::{LibraryConfig, is_audio, skipped_dir};

/// Changes are passed on after this long without a new one...
const SETTLE: Duration = Duration::from_millis(800);
/// ...but never later than this after the first.
const SETTLE_MAX: Duration = Duration::from_secs(4);
/// How often unwatched folders are looked for.
const LOOK_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Paths {
        /// Audio files and folders that appeared or changed, and library
        /// folders that came back or went away.
        touched: Vec<PathBuf>,
        /// Paths that no longer exist, maybe folders (Windows does not say).
        gone: Vec<PathBuf>,
    },
    /// Too much happened at once for Windows to list it.
    Everything,
}

enum Msg {
    Config(LibraryConfig),
    Event(notify::Result<notify::Event>),
    Stop,
}

/// Handle on the watching thread; dropping it ends the thread.
pub struct FolderWatch {
    tx: Sender<Msg>,
}

impl FolderWatch {
    pub fn start(config: LibraryConfig, report: impl Fn(Change) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let events = tx.clone();
        let _ = thread::Builder::new()
            .name("lama-watch".into())
            .spawn(move || {
                let watcher = notify::recommended_watcher(move |e| {
                    let _ = events.send(Msg::Event(e));
                });
                let mut w = Watch {
                    config: LibraryConfig::default(),
                    watcher: watcher.ok(),
                    roots: BTreeMap::new(),
                    pending: Pending::default(),
                    looked: Instant::now(),
                };
                w.set_config(config);
                w.run(&rx, report);
            });
        Self { tx }
    }

    pub fn set_config(&self, config: LibraryConfig) {
        let _ = self.tx.send(Msg::Config(config));
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

/// How a library folder is followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Watched,
    /// On a drive that can be ejected: only its presence is checked.
    Checked {
        present: bool,
    },
    /// Cannot be reached (or watched) now.
    Missing,
}

#[derive(Default)]
struct Pending {
    touched: HashSet<PathBuf>,
    gone: HashSet<PathBuf>,
    everything: bool,
    /// First and latest report.
    since: Option<(Instant, Instant)>,
}

impl Pending {
    fn mark(&mut self) {
        let now = Instant::now();
        let first = self.since.map_or(now, |(first, _)| first);
        self.since = Some((first, now));
    }

    fn due(&self) -> Option<Instant> {
        self.since
            .map(|(first, last)| (last + SETTLE).min(first + SETTLE_MAX))
    }

    fn take(&mut self) -> Change {
        let p = std::mem::take(self);
        if p.everything {
            Change::Everything
        } else {
            Change::Paths {
                touched: p.touched.into_iter().collect(),
                gone: p.gone.into_iter().collect(),
            }
        }
    }
}

struct Watch {
    config: LibraryConfig,
    /// `None` if Windows refused: then folders are only checked.
    watcher: Option<RecommendedWatcher>,
    roots: BTreeMap<PathBuf, Root>,
    pending: Pending,
    looked: Instant,
}

impl Watch {
    fn run(mut self, rx: &Receiver<Msg>, report: impl Fn(Change)) {
        loop {
            // Sleeps for good when nothing is pending and all is watched.
            let look = self
                .roots
                .values()
                .any(|r| *r != Root::Watched)
                .then(|| self.looked + LOOK_EVERY);
            let wake = [self.pending.due(), look].into_iter().flatten().min();
            let msg = match wake {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match msg {
                Ok(Msg::Config(c)) => self.set_config(c),
                Ok(Msg::Event(e)) => self.event(e),
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            if look.is_some_and(|t| t <= now) {
                self.look();
            }
            if self.pending.due().is_some_and(|t| t <= now) {
                report(self.pending.take());
            }
        }
    }

    fn set_config(&mut self, config: LibraryConfig) {
        let old: Vec<PathBuf> = self.roots.keys().cloned().collect();
        for root in old {
            if !config.roots.contains(&root) {
                self.unwatch(&root);
                self.roots.remove(&root);
            }
        }
        for root in &config.roots {
            if !self.roots.contains_key(root) {
                let state = self.attach(root);
                self.roots.insert(root.clone(), state);
            }
        }
        self.config = config;
    }

    fn attach(&mut self, root: &Path) -> Root {
        if ejectable(root) {
            return Root::Checked {
                present: root.is_dir(),
            };
        }
        let watched = self
            .watcher
            .as_mut()
            .is_some_and(|w| w.watch(root, RecursiveMode::Recursive).is_ok());
        if watched {
            Root::Watched
        } else if reachable(root) {
            Root::Checked { present: true }
        } else {
            Root::Missing
        }
    }

    fn unwatch(&mut self, root: &Path) {
        if let Some(w) = &mut self.watcher {
            let _ = w.unwatch(root);
        }
    }

    /// Looks for folders that are not watched: did they come or go?
    fn look(&mut self) {
        let waiting: Vec<(PathBuf, Root)> = self
            .roots
            .iter()
            .filter(|(_, r)| **r != Root::Watched)
            .map(|(p, r)| (p.clone(), *r))
            .collect();
        for (root, before) in waiting {
            let present = reachable(&root);
            let was = before == Root::Checked { present: true };
            if present == was {
                continue;
            }
            let now = if present {
                self.attach(&root)
            } else {
                Root::Missing
            };
            self.roots.insert(root.clone(), now);
            self.pending.touched.insert(root);
            self.pending.mark();
        }
        self.looked = Instant::now();
    }

    fn event(&mut self, event: notify::Result<notify::Event>) {
        let event = match event {
            Ok(e) if e.need_rescan() => {
                self.pending.everything = true;
                self.pending.mark();
                return;
            }
            Ok(e) => e,
            // The watch broke (e.g. a network drive went away): wait for it.
            Err(e) => {
                for p in e.paths {
                    self.lost(&p);
                }
                return;
            }
        };
        for path in event.paths {
            if self.roots.contains_key(&path) {
                // The library folder itself was deleted or renamed.
                if matches!(event.kind, EventKind::Remove(_)) {
                    self.lost(&path);
                }
                continue;
            }
            if !in_view(&self.config, &path) {
                continue;
            }
            let audio = is_audio(&path);
            let pending = &mut self.pending;
            let new = match event.kind {
                EventKind::Create(CreateKind::Folder) => pending.touched.insert(path),
                EventKind::Create(_) | EventKind::Modify(ModifyKind::Any) if audio => {
                    pending.touched.insert(path)
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::To)) if audio || path.is_dir() => {
                    pending.touched.insert(path)
                }
                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                    pending.gone.insert(path)
                }
                _ => continue,
            };
            // A file being written reports all the time: that counts too,
            // so its tags are read once it is complete.
            if new || audio {
                self.pending.mark();
            }
        }
    }

    fn lost(&mut self, root: &Path) {
        if self.roots.contains_key(root) {
            self.unwatch(root);
            self.roots.insert(root.to_path_buf(), Root::Missing);
            self.looked = Instant::now();
            self.pending.touched.insert(root.to_path_buf());
            self.pending.mark();
        }
    }
}

/// Whether the library would scan this place: inside a library folder, not
/// left out, and not in a system folder below it.
fn in_view(config: &LibraryConfig, path: &Path) -> bool {
    let Some(rel) = config.roots.iter().find_map(|r| path.strip_prefix(r).ok()) else {
        return false;
    };
    !config.is_excluded(path)
        && !rel
            .components()
            .any(|c| skipped_dir(&c.as_os_str().to_string_lossy()))
}

/// Without touching a disk that is not there.
fn reachable(root: &Path) -> bool {
    #[cfg(windows)]
    if !crate::win32::drive_present(root) {
        return false;
    }
    root.is_dir()
}

fn ejectable(root: &Path) -> bool {
    #[cfg(windows)]
    return crate::win32::drive_ejectable(root);
    #[cfg(not(windows))]
    {
        let _ = root;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_and_excluded_folders_are_out_of_view() {
        let mut c = LibraryConfig {
            roots: vec![PathBuf::from(r"D:\")],
            ..LibraryConfig::default()
        };
        c.exclude(PathBuf::from(r"D:\Sample"));
        assert!(in_view(&c, Path::new(r"D:\Muzyka\a.mp3")));
        assert!(!in_view(&c, Path::new(r"D:\Sample\kick.wav")));
        assert!(!in_view(&c, Path::new(r"D:\$RECYCLE.BIN\S-1\a.mp3")));
        assert!(!in_view(&c, Path::new(r"D:\kod\.git\a.mp3")));
        assert!(!in_view(&c, Path::new(r"E:\a.mp3")));
        // A root inside a skipped folder was chosen on purpose.
        c.roots = vec![PathBuf::from(r"C:\Users\x\AppData\Muzyka")];
        assert!(in_view(&c, Path::new(r"C:\Users\x\AppData\Muzyka\a.mp3")));
    }

    #[test]
    fn changes_wait_until_they_settle_but_not_forever() {
        let mut p = Pending::default();
        assert_eq!(p.due(), None);
        let start = Instant::now();
        p.since = Some((start, start));
        assert_eq!(p.due(), Some(start + SETTLE));
        p.since = Some((start, start + Duration::from_secs(60)));
        assert_eq!(p.due(), Some(start + SETTLE_MAX));
        p.touched.insert(PathBuf::from("a"));
        assert!(matches!(p.take(), Change::Paths { touched, .. } if touched.len() == 1));
        assert_eq!(p.due(), None);
    }
}
