// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Playlist files in the windows (SPEC section 7): the "Lista" menu of the
//! playlist window, "Dodaj do playlisty", and the short messages about them.
//! Dialogs and files are handled on threads of their own, so a slow disk
//! never stops the windows.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportId};

use crate::app::{Action, State, StateRef};
use crate::lang;
use crate::playlist::{self, Loaded};
use crate::queue::Entry;
use crate::ui::chrome;

/// Playlists remembered for the menus.
const RECENT: usize = 8;
/// How long a message stays in place of the status line.
const NOTE_TIME: Duration = Duration::from_secs(6);

/// Something to do with a playlist file.
#[derive(Clone, Debug)]
pub enum Request {
    /// Ask for a file, then put it in place of the queue, or at its end.
    Open { append: bool },
    /// The same with a known file, in place of the queue.
    OpenFile(PathBuf),
    /// Show the field for a network address.
    TypeAddress,
    /// Ask for a file and write the queue to it.
    Save,
    /// Add tracks to this playlist, or ask which one.
    Add(Vec<Entry>, Option<PathBuf>),
}

/// A short message shown in the playlist's and the library's status line.
#[derive(Clone, Debug)]
pub struct Note {
    pub text: String,
    pub error: bool,
    at: Instant,
}

impl State {
    pub fn set_note(&mut self, text: String, error: bool) {
        self.note = Some(Note {
            text,
            error,
            at: Instant::now(),
        });
    }

    /// The message to show now, if any; the window repaints when it expires.
    pub fn current_note(&self, ctx: &egui::Context) -> Option<&Note> {
        let note = self.note.as_ref()?;
        let left = NOTE_TIME.checked_sub(note.at.elapsed())?;
        ctx.request_repaint_after(left);
        Some(note)
    }

    fn remember_playlist(&mut self, path: &Path) {
        self.playlists.retain(|p| p != path);
        self.playlists.insert(0, path.to_owned());
        self.playlists.truncate(RECENT);
    }
}

// --- Menus ----------------------------------------------------------------------

/// "Dodaj do playlisty" with the recent ones and "Inna lub nowa…". Returns
/// the chosen file (`None` inside: ask).
pub fn add_menu(ui: &mut egui::Ui, recent: &[PathBuf]) -> Option<Option<PathBuf>> {
    let mut chosen = None;
    ui.menu_button(lang::t().add_to_playlist, |ui| {
        if let Some(p) = recent_items(ui, recent) {
            chosen = Some(Some(p));
        }
        if !recent.is_empty() {
            ui.separator();
        }
        if ui
            .button(lang::t().other_playlist)
            .on_hover_text(lang::t().other_playlist_hint)
            .clicked()
        {
            chosen = Some(None);
            ui.close();
        }
    });
    chosen
}

/// Open, append, save and the recent playlists.
pub fn list_menu(ui: &mut egui::Ui, recent: &[PathBuf], queue_empty: bool) -> Option<Request> {
    let mut chosen = None;
    let item = |ui: &mut egui::Ui,
                chosen: &mut Option<Request>,
                on: bool,
                button: egui::Button<'_>,
                r: Request| {
        if ui.add_enabled(on, button).clicked() {
            *chosen = Some(r);
            ui.close();
        }
    };
    item(
        ui,
        &mut chosen,
        true,
        egui::Button::new(lang::t().open_playlist).shortcut_text("Ctrl+O"),
        Request::Open { append: false },
    );
    item(
        ui,
        &mut chosen,
        true,
        egui::Button::new(lang::t().append_playlist),
        Request::Open { append: true },
    );
    let address = ui
        .button(lang::t().add_address)
        .on_hover_text(lang::t().add_address_hint);
    if address.clicked() {
        chosen = Some(Request::TypeAddress);
        ui.close();
    }
    item(
        ui,
        &mut chosen,
        !queue_empty,
        egui::Button::new(lang::t().save_playlist).shortcut_text("Ctrl+S"),
        Request::Save,
    );
    if !recent.is_empty() {
        ui.separator();
        ui.menu_button(lang::t().recent, |ui| {
            if let Some(p) = recent_items(ui, recent) {
                chosen = Some(Request::OpenFile(p));
            }
        });
    }
    chosen
}

fn recent_items(ui: &mut egui::Ui, recent: &[PathBuf]) -> Option<PathBuf> {
    let mut chosen = None;
    for p in recent {
        if ui
            .button(playlist::name(p))
            .on_hover_text(p.to_string_lossy())
            .clicked()
        {
            chosen = Some(p.clone());
            ui.close();
        }
    }
    chosen
}

// --- Doing it -------------------------------------------------------------------

/// Starts a request; the result comes back as an `Action` and a note.
pub fn start(ctx: &egui::Context, state: &StateRef, s: &mut State, request: Request) {
    if matches!(request, Request::TypeAddress) {
        s.typed_address = Some(String::new());
        return;
    }
    let asks = !matches!(request, Request::OpenFile(_) | Request::Add(_, Some(_)));
    if asks {
        // One dialog at a time.
        if s.file_dialog {
            return;
        }
        s.file_dialog = true;
    }
    let folder = s
        .playlists
        .first()
        .and_then(|p| p.parent())
        .map(Path::to_owned)
        .or_else(music_folder);
    // Saving the opened playlist again is the usual case. With the
    // extension: the dialog takes the end of "Rock 1.5" for one.
    let name = match (&request, &s.playlist_file) {
        (Request::Save, Some(p)) => {
            // A `.pls` is saved as our own kind.
            let p = if playlist::is_playlist(p) {
                p.clone()
            } else {
                p.with_extension("m3u8")
            };
            p.file_name().map(|n| n.to_string_lossy().into_owned())
        }
        _ => None,
    }
    .unwrap_or_default();
    let (ctx, state) = (ctx.clone(), state.clone());
    std::thread::spawn(move || {
        run(&state, request, folder.as_deref(), &name);
        if asks {
            state.lock().unwrap().file_dialog = false;
        }
        ctx.request_repaint_of(ViewportId::ROOT);
        for w in chrome::CHILDREN {
            ctx.request_repaint_of(w.id());
        }
    });
}

/// Where the first dialog starts; later ones start at the latest playlist.
fn music_folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Music");
    dir.is_dir().then_some(dir)
}

fn run(state: &StateRef, request: Request, folder: Option<&Path>, name: &str) {
    match request {
        Request::Open { append } => {
            let title = if append {
                lang::t().append_dialog
            } else {
                lang::t().open_dialog
            };
            if let Some(p) = dialog::open(title, folder) {
                open(state, p, append);
            }
        }
        Request::OpenFile(p) => open(state, p, false),
        Request::TypeAddress => {}
        Request::Save => {
            let Some(picked) = dialog::save(folder, name) else {
                return;
            };
            let path = with_extension(picked.clone());
            // The dialog has asked only about the name as it was typed.
            if path != picked && path.exists() {
                let text = lang::playlist_exists(&playlist::name(&path));
                state.lock().unwrap().set_note(text, true);
                return;
            }
            let entries = state.lock().unwrap().queue.entries().to_vec();
            let result = playlist::save(&path, &entries);
            let mut s = state.lock().unwrap();
            match result {
                Ok(()) => {
                    let text = lang::playlist_saved(&playlist::name(&path), entries.len());
                    s.set_note(text, false);
                    s.remember_playlist(&path);
                    s.playlist_file = Some(path);
                }
                Err(e) => failed(&mut s, lang::t().cannot_save, &path, &e),
            }
        }
        Request::Add(entries, known) => {
            let create = known.is_none();
            let Some(path) = known.or_else(|| dialog::add(folder)) else {
                return;
            };
            let path = with_extension(path);
            let result = playlist::append(&path, &entries, create);
            let mut s = state.lock().unwrap();
            match result {
                Ok(()) => {
                    let text = lang::added_to_playlist(&playlist::name(&path), entries.len());
                    s.set_note(text, false);
                    s.remember_playlist(&path);
                }
                Err(e) => failed(&mut s, lang::t().cannot_add, &path, &e),
            }
        }
    }
}

fn open(state: &StateRef, path: PathBuf, append: bool) {
    let result = if playlist::is_readable(&path) {
        playlist::load(&path)
    } else {
        Err(ErrorKind::FileTooLarge.into())
    };
    let mut s = state.lock().unwrap();
    match result {
        Ok(loaded) => {
            let (text, ok) = loaded_note(&playlist::name(&path), &loaded);
            s.set_note(text, !ok);
            // An empty playlist does not wipe the queue.
            if ok {
                // The menu also offers to add tracks to those it lists.
                if playlist::is_playlist(&path) {
                    s.remember_playlist(&path);
                }
                s.actions.push(Action::LoadPlaylist {
                    entries: loaded.entries,
                    file: path,
                    append,
                });
            }
        }
        Err(e) => failed(&mut s, lang::t().cannot_open, &path, &e),
    }
}

/// The message about a playlist just read, and whether there is anything in it.
fn loaded_note(name: &str, loaded: &Loaded) -> (String, bool) {
    let n = loaded.entries.len();
    let text = lang::current().playlist_read(name, n, loaded.skipped_urls);
    (text, n > 0)
}

fn failed(s: &mut State, what: &str, path: &Path, e: &Error) {
    let why = match e.kind() {
        ErrorKind::NotFound => {
            // Gone for good, not on a drive that is unplugged now.
            if path.parent().is_some_and(Path::is_dir) {
                s.playlists.retain(|p| p != path);
            }
            lang::t().no_such_file.to_owned()
        }
        ErrorKind::PermissionDenied => lang::t().no_access.to_owned(),
        ErrorKind::FileTooLarge => lang::t().not_a_playlist.to_owned(),
        ErrorKind::InvalidData => lang::t().old_encoding.to_owned(),
        _ => e.to_string(),
    };
    s.set_note(
        format!("{what} {}: {why}", lang::quoted(&playlist::name(path))),
        true,
    );
}

/// "Rock 1.5" typed into the dialog is a name, not a file type.
fn with_extension(path: PathBuf) -> PathBuf {
    if playlist::is_playlist(&path) {
        return path;
    }
    let mut p = path.into_os_string();
    p.push(".m3u8");
    p.into()
}

#[cfg(windows)]
mod dialog {
    use std::path::{Path, PathBuf};

    use crate::lang;
    use crate::win32::{FileDialog, FileKind, pick_file};

    fn pick(kind: FileDialog, title: &str, folder: Option<&Path>, name: &str) -> Option<PathBuf> {
        let files = FileKind {
            label: lang::t().playlist_files,
            // `.pls` is only read.
            extensions: match kind {
                FileDialog::Open => &["m3u8", "m3u", "pls"],
                _ => &["m3u8", "m3u"],
            },
        };
        pick_file(kind, files, title, folder, name)
    }

    pub fn open(title: &str, folder: Option<&Path>) -> Option<PathBuf> {
        pick(FileDialog::Open, title, folder, "")
    }

    pub fn save(folder: Option<&Path>, name: &str) -> Option<PathBuf> {
        pick(FileDialog::Save, lang::t().save_dialog, folder, name)
    }

    pub fn add(folder: Option<&Path>) -> Option<PathBuf> {
        let title = lang::t().add_dialog;
        pick(FileDialog::Add, title, folder, "")
    }
}

#[cfg(not(windows))]
mod dialog {
    use std::path::{Path, PathBuf};

    pub fn open(_: &str, _: Option<&Path>) -> Option<PathBuf> {
        None
    }
    pub fn save(_: Option<&Path>, _: &str) -> Option<PathBuf> {
        None
    }
    pub fn add(_: Option<&Path>) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_names_get_the_extension() {
        for (typed, file) in [
            (r"D:\Rock", r"D:\Rock.m3u8"),
            (r"D:\Rock 1.5", r"D:\Rock 1.5.m3u8"),
            (r"D:\Rock.M3U", r"D:\Rock.M3U"),
        ] {
            assert_eq!(with_extension(typed.into()), PathBuf::from(file));
        }
    }
}
