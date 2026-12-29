// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Queue entries whose files vanish and come back (SPEC section 7).
//!
//! The `lama-presence` thread looks through the whole queue only when asked
//! to: something changed in a library folder, a track did not play, a window
//! of the player got the focus. Greyed out entries are looked for every few
//! seconds, so they come back by themselves; with none, the thread sleeps.
//!
//! A file that was gone counts as fine as soon as it is there again. One
//! that is there but does not play (damaged, or still being copied) is tried
//! again only after it changed.

use std::collections::{HashMap, HashSet};
use std::fs::{File, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::audio::is_address;
use crate::queue::EntryId;
use crate::tags::{self, Tags};

/// How often greyed out entries are looked for.
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// Shortest time between two passes over the whole queue.
const CHECK_EVERY: Duration = Duration::from_secs(3);
/// A slow pass (huge queue, slow disk) is followed by a rest this many times
/// longer.
const REST: u32 = 20;

/// A queue entry, as the thread sees it.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: EntryId,
    pub path: PathBuf,
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The file is not there any more.
    Gone(EntryId),
    /// The file can be played again. Without tags, they are yet to be read.
    Back(EntryId, Option<Tags>),
}

enum Msg {
    Check,
    Greyed,
    Stop,
}

/// Asks the thread for work; cheap to copy around.
#[derive(Clone)]
pub struct Asker(Sender<Msg>);

impl Asker {
    /// Files may have vanished: look at the whole queue soon.
    pub fn check(&self) {
        let _ = self.0.send(Msg::Check);
    }

    /// Entries were greyed out: watch for their return.
    pub fn greyed(&self) {
        let _ = self.0.send(Msg::Greyed);
    }
}

/// Handle on the thread; dropping it ends the thread.
pub struct Presence {
    asker: Asker,
    news: Receiver<News>,
}

impl Presence {
    /// `queue` lists the entries: all, or (with `true`) the greyed out ones.
    /// `wake` is called after each piece of news.
    pub fn start(
        queue: impl Fn(bool) -> Vec<Item> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let (news_tx, news) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("lama-presence".into())
            .spawn(move || {
                run(&rx, queue, |n| {
                    let _ = news_tx.send(n);
                    wake();
                });
            });
        Self {
            asker: Asker(tx),
            news,
        }
    }

    pub fn asker(&self) -> &Asker {
        &self.asker
    }

    pub fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let _ = self.asker.0.send(Msg::Stop);
    }
}

fn run(rx: &Receiver<Msg>, queue: impl Fn(bool) -> Vec<Item>, mut report: impl FnMut(News)) {
    let mut checker = Checker::default();
    // When to look for greyed out entries and when to look at all of them.
    let mut look: Option<Instant> = None;
    let mut check: Option<Instant> = None;
    let mut rested = Instant::now();
    loop {
        let msg = match [look, check].into_iter().flatten().min() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let start = Instant::now();
        match msg {
            Ok(Msg::Check) => {
                check.get_or_insert(rested.max(start));
            }
            Ok(Msg::Greyed) => {
                look.get_or_insert(start + LOOK_EVERY);
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let due = |at: Option<Instant>| at.is_some_and(|t| t <= start);
        if due(check) {
            checker.check(&queue(false), &mut report);
            check = None;
            rested = Instant::now() + CHECK_EVERY.max(start.elapsed() * REST);
        } else if due(look) {
            let greyed = queue(true);
            checker.check(&greyed, &mut report);
            let rest = LOOK_EVERY.max(start.elapsed() * REST);
            look = (!greyed.is_empty()).then(|| Instant::now() + rest);
        }
    }
}

/// Modification time and size.
type Stamp = (Option<SystemTime>, u64);

#[derive(Default)]
struct Checker {
    /// Entries whose files were seen to be missing.
    absent: HashSet<EntryId>,
    /// Files that are there but do not play, as they were when tried.
    broken: HashMap<EntryId, Stamp>,
}

impl Checker {
    fn check(&mut self, items: &[Item], report: &mut impl FnMut(News)) {
        // An unplugged drive or a deleted folder is asked about once, not
        // for each of its files.
        let mut folders: HashMap<&Path, bool> = HashMap::new();
        // Network addresses are never asked about unless they are to play.
        for item in items.iter().filter(|i| !is_address(&i.path)) {
            let folder = item.path.parent().unwrap_or(&item.path);
            let there = *folders.entry(folder).or_insert_with(|| there(folder));
            let file = there.then(|| present(&item.path)).flatten();
            match file {
                None => {
                    self.broken.remove(&item.id);
                    self.absent.insert(item.id);
                    if !item.unavailable {
                        report(News::Gone(item.id));
                    }
                }
                Some(_) if !item.unavailable => {
                    self.absent.remove(&item.id);
                }
                Some(_) if self.absent.remove(&item.id) => {
                    report(News::Back(item.id, None));
                }
                Some(Found::Hidden) => {}
                Some(Found::File(meta)) => {
                    let stamp = (meta.modified().ok(), meta.len());
                    // Held by another program: ask again next time.
                    if self.broken.get(&item.id) == Some(&stamp) || File::open(&item.path).is_err()
                    {
                        continue;
                    }
                    if crate::audio::probe(&item.path).is_ok() {
                        self.broken.remove(&item.id);
                        report(News::Back(item.id, tags::read(&item.path)));
                    } else {
                        self.broken.insert(item.id, stamp);
                    }
                }
            }
        }
    }
}

enum Found {
    File(Metadata),
    /// It is there, but Windows does not let us look at it.
    Hidden,
}

fn present(path: &Path) -> Option<Found> {
    match std::fs::metadata(path) {
        Ok(m) => Some(Found::File(m)),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Some(Found::Hidden),
        Err(_) => None,
    }
}

/// Whether there is something at `path` now. A network address has to be
/// tried.
pub fn there(path: &Path) -> bool {
    is_address(path) || (drive_present(path) && present(path).is_some())
}

fn drive_present(path: &Path) -> bool {
    #[cfg(windows)]
    return crate::win32::drive_present(path);
    #[cfg(not(windows))]
    {
        let _ = path;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("lama-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn item(&self, id: EntryId, file: &str, unavailable: bool) -> Item {
            Item {
                id,
                path: self.0.join(file),
                unavailable,
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn news(c: &mut Checker, items: &[Item]) -> Vec<News> {
        let mut out = Vec::new();
        c.check(items, &mut |n| out.push(n));
        out
    }

    /// One second of silence as a WAV file.
    fn wav() -> Vec<u8> {
        let data = 16_000u32;
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(8_000u32.to_le_bytes());
        w.extend(16_000u32.to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend(data.to_le_bytes());
        w.resize(w.len() + data as usize, 0);
        w
    }

    #[test]
    fn a_vanished_file_is_reported_and_comes_back() {
        let dir = Folder::new("presence");
        std::fs::create_dir_all(dir.0.join("album")).unwrap();
        for f in ["a.wav", "album/b.wav"] {
            std::fs::write(dir.0.join(f), wav()).unwrap();
        }
        let items = |grey| {
            [
                dir.item(1, "a.wav", false),
                dir.item(2, "album/b.wav", grey),
            ]
        };
        let mut c = Checker::default();
        assert_eq!(news(&mut c, &items(false)), []);
        // The whole folder goes away and returns.
        std::fs::rename(dir.0.join("album"), dir.0.join("x")).unwrap();
        assert_eq!(news(&mut c, &items(false)), [News::Gone(2)]);
        assert_eq!(news(&mut c, &items(true)), []);
        std::fs::rename(dir.0.join("x"), dir.0.join("album")).unwrap();
        assert_eq!(news(&mut c, &items(true)), [News::Back(2, None)]);
        assert_eq!(news(&mut c, &items(false)), []);
    }

    #[test]
    fn a_damaged_file_waits_until_it_changes() {
        let dir = Folder::new("damaged");
        let item = [dir.item(7, "c.wav", true)];
        std::fs::write(&item[0].path, "half a file").unwrap();
        let mut c = Checker::default();
        assert_eq!(news(&mut c, &item), []);
        assert!(c.broken.contains_key(&7));
        assert_eq!(news(&mut c, &item), []);
        // The copying is done.
        std::fs::write(&item[0].path, wav()).unwrap();
        let got = news(&mut c, &item);
        let [News::Back(7, Some(tags))] = &got[..] else {
            panic!("{got:?}");
        };
        assert_eq!(tags.duration, Some(Duration::from_secs(1)));
        assert!(c.broken.is_empty());
    }

    #[test]
    fn the_thread_sleeps_unless_asked() {
        let dir = Folder::new("asked");
        let item = dir.item(3, "d.wav", false);
        let (asked, times) = mpsc::channel();
        let (wake, woken) = mpsc::channel();
        let p = Presence::start(
            move |_| {
                let _ = asked.send(());
                vec![item.clone()]
            },
            move || {
                let _ = wake.send(());
            },
        );
        assert!(times.recv_timeout(Duration::from_millis(200)).is_err());
        p.asker().check();
        woken.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(p.news(), [News::Gone(3)]);
    }

    /// `cargo test --release --lib presence -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn time_of_a_large_queue() {
        let dir = Folder::new("many");
        let items: Vec<Item> = (0..40_000)
            .map(|i| dir.item(i, &format!("{:03}/{i}.mp3", i / 40), false))
            .collect();
        for i in &items {
            std::fs::create_dir_all(i.path.parent().unwrap()).unwrap();
            std::fs::write(&i.path, "").unwrap();
        }
        let mut c = Checker::default();
        let t = Instant::now();
        assert_eq!(news(&mut c, &items), []);
        println!("all there: {:?}", t.elapsed());
        std::fs::remove_dir_all(&dir.0).unwrap();
        let t = Instant::now();
        assert_eq!(news(&mut c, &items).len(), items.len());
        println!("all gone: {:?}", t.elapsed());
    }
}
