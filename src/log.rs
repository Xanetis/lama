// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! What went wrong, for later (SPEC section 15): a crash with its call
//! stack, a file that would not play, a lost sound device. One file per run
//! in `logs` of the data folder, made only when there is something to
//! write; the latest ten are kept. Nothing leaves the computer.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Files kept.
const KEEP: usize = 10;
/// Lines per run: thousands of broken files must not fill the disk.
const MAX_LINES: u32 = 1000;

struct Log {
    folder: PathBuf,
    file: Option<PathBuf>,
    lines: u32,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// The folder shown by "Pokaż logi".
pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

pub fn init(data_dir: &Path) {
    if let Ok(mut log) = LOG.lock() {
        *log = Some(Log {
            folder: folder(data_dir),
            file: None,
            lines: 0,
        });
    }
}

/// Writes one event; without `init` (in tests) does nothing. Returns the
/// file it went to.
pub fn line(text: &str) -> Option<PathBuf> {
    // Not `lock`: a crash while writing here would wait for itself forever.
    LOG.try_lock().ok()?.as_mut()?.write(text)
}

impl Log {
    fn write(&mut self, text: &str) -> Option<PathBuf> {
        if self.lines >= MAX_LINES {
            return self.file.clone();
        }
        self.lines += 1;
        let first = self.file.is_none();
        if first {
            std::fs::create_dir_all(&self.folder).ok()?;
            prune(&self.folder, KEEP - 1);
            // Sorts by date; no colons in file names.
            let name = format!("lama {}.txt", now().replace(':', "-"));
            self.file = Some(self.folder.join(name));
        }
        let path = self.file.clone()?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        let mut out = String::new();
        if first {
            out = format!("Lama {}\n\n", crate::VERSION);
        }
        out += &format!("{}  {text}\n", now());
        if self.lines == MAX_LINES {
            out += "(too much, no more in this run)\n";
        }
        file.write_all(out.as_bytes()).ok()?;
        Some(path)
    }
}

/// Leaves the latest `keep` logs.
fn prune(folder: &Path, keep: usize) {
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    let mut logs: Vec<PathBuf> = files
        .filter_map(|f| Some(f.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("lama ") && name.ends_with(".txt")
        })
        .collect();
    logs.sort();
    for old in logs.iter().rev().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}

/// Local time as `2026-12-29 21:05:33`.
fn now() -> String {
    #[cfg(windows)]
    {
        let [y, mo, d, h, mi, s] = crate::win32::local_time();
        format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
    }
    #[cfg(not(windows))]
    {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        format!("{}", t.map_or(0, |t| t.as_secs()))
    }
}

/// From now on every panic is logged with its call stack. One on the main
/// thread is the end of the program: `farewell` tells the user (it gets the
/// log file), then the process ends.
pub fn catch_panics(farewell: fn(Option<PathBuf>)) {
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        let file = line(&format!(
            "CRASH in thread \"{}\": {panic}\n{}",
            thread.name().unwrap_or("?"),
            std::backtrace::Backtrace::force_capture()
        ));
        if thread.id() == main {
            // On a thread of its own: a message box here would run the
            // windows of the thread that is just falling apart.
            let _ = std::thread::spawn(move || farewell(file)).join();
            std::process::exit(101);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_per_run_and_only_the_latest_stay() {
        let dir = std::env::temp_dir().join(format!("lama-log-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        for i in 10..25 {
            std::fs::write(dir.join(format!("lama 2020-01-{i} 10-00-00.txt")), "x").unwrap();
        }
        std::fs::write(dir.join("notatki.txt"), "not ours").unwrap();
        let mut log = Log {
            folder: dir.clone(),
            file: None,
            lines: 0,
        };
        let a = log.write("first").unwrap();
        let b = log.write("second").unwrap();
        assert_eq!(a, b);
        let text = std::fs::read_to_string(&a).unwrap();
        assert!(text.starts_with("Lama ") && text.contains("first") && text.contains("second"));

        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), KEEP + 1, "{names:?}");
        assert!(names.contains(&"notatki.txt".to_owned()));
        assert!(names[0].contains("2020-01-16"), "{names:?}");

        for _ in 0..2 * MAX_LINES {
            log.write("again");
        }
        let text = std::fs::read_to_string(&a).unwrap();
        assert!(text.lines().count() < MAX_LINES as usize + 10);
        std::fs::remove_dir_all(&dir).ok();
    }
}
