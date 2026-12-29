// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The library window (SPEC section 6): search, the two views, the folder
//! settings and dragging tracks into the playlist. Everything heavy
//! (filtering, sorting, the folder tree) comes ready from the library
//! thread; this only draws the visible rows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Shape,
    Stroke, ViewportId, pos2, vec2,
};

use crate::app::{Action, Placement, State, StateRef, mmss, push_action};
use crate::lang;
use crate::library::{self, Query, Row, Scan, Snapshot, Sort, Track, View};
use crate::queue::Entry;
use crate::stations;
use crate::ui::chrome::{self, LayoutRef, Win};
use crate::ui::icons::{self, Face};
use crate::ui::playlists;
use crate::ui::radio_view;
use crate::ui::theme::{CURRENT, ERROR, GREEN, GRIP, SELECTION, UNAVAILABLE};

pub(super) const ROW_H: f32 = 17.0;
const INDENT: f32 = 12.0;
/// Space kept free at the bottom: the status line and the resize grip.
const STATUS_H: f32 = 16.0;

/// The window's own state (kept in `State`, only this window touches it).
#[derive(Default)]
pub struct LibraryUi {
    /// What the window wants to see; sent to the library thread on change.
    pub query: Query,
    sent: Option<Query>,
    /// Paths of selected tracks and folders, addresses of stations.
    pub(super) selected: HashSet<PathBuf>,
    /// Where a Shift+click range starts.
    pub(super) anchor: Option<PathBuf>,
    /// Folder settings shown instead of the list.
    pub settings: bool,
    /// Tracks being dragged towards the playlist.
    pub drag: Option<Vec<Entry>>,
    /// The "Radio" tab is chosen.
    pub radio: bool,
    pub(super) station_form: Option<radio_view::Form>,
    /// Where in the list of stations the dragged ones would land.
    pub(super) station_slot: Option<usize>,
    /// The folder dialog is open.
    picking: bool,
}

impl LibraryUi {
    /// The stations are on the screen: new addresses are for them.
    pub fn shows_radio(&self) -> bool {
        self.radio && !self.settings
    }
}

impl State {
    /// Sends the library settings to the library thread (and, through the
    /// state snapshot, to `stan.json`).
    pub fn library_config_changed(&self) {
        if let Some(l) = &self.library {
            l.set_config(self.library_config.clone());
        }
    }
}

enum Choice {
    Add(Placement),
    /// To a playlist file (none: ask which).
    AddToPlaylist(Option<PathBuf>),
    ShowInExplorer(PathBuf),
    Exclude(PathBuf),
    RemoveRoot(PathBuf),
}

pub fn content(ui: &mut egui::Ui, state: &StateRef, layout: &LayoutRef) {
    let ctx = ui.ctx().clone();
    let mut actions: Vec<Action> = Vec::new();
    let mut s = state.lock().unwrap();
    let Some(snap) = s.library.as_ref().map(library::Library::snapshot) else {
        return;
    };

    top_bar(ui, &mut s);
    let mut area = ui.available_rect_before_wrap();
    area.max.y -= STATUS_H;
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
    if s.library_ui.settings {
        settings(&mut inner, &mut s, state);
    } else if s.library_ui.radio {
        radio_view::content(&mut inner, &mut s, &mut actions);
    } else if s.library_config.roots.is_empty() {
        inner.add_space(8.0);
        inner.label(RichText::new(lang::t().library_empty).color(UNAVAILABLE));
    } else {
        list(&mut inner, &mut s, &snap, &mut actions);
    }
    status_line(ui, &s, &snap, area);
    drag_and_drop(&ctx, &mut s, layout, &mut actions);

    // The library thread works out the rows for what the window wants.
    if s.library_ui.sent.as_ref() != Some(&s.library_ui.query) {
        let q = s.library_ui.query.clone();
        if let Some(l) = &s.library {
            l.set_query(q.clone());
        }
        s.library_ui.sent = Some(q);
    }
    drop(s);
    for a in actions {
        push_action(&ctx, state, a);
    }
}

/// Search field, view switches, sort order, options.
fn top_bar(ui: &mut egui::Ui, s: &mut State) {
    let lib = &mut s.library_ui;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let edit = ui.add(
            egui::TextEdit::singleline(&mut lib.query.text)
                .hint_text(lang::t().search)
                .desired_width(ui.available_width() - 24.0),
        );
        // Escape has just taken the focus away.
        let focused = edit.has_focus() || edit.lost_focus();
        if focused && ui.input(|i| i.key_pressed(Key::Escape)) {
            lib.query.text.clear();
        }
        if ui
            .add_enabled(!lib.query.text.is_empty(), egui::Button::new("×"))
            .on_hover_text(lang::t().clear_search)
            .clicked()
        {
            lib.query.text.clear();
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for (view, label) in [
            (Some(View::Tracks), lang::t().tracks_view),
            (Some(View::Folders), lang::t().folders_view),
            (None, lang::t().radio_view),
        ] {
            let shown = (!lib.radio).then_some(lib.query.view);
            let on = shown == view && !lib.settings;
            if icons::classic_button(ui, vec2(56.0, 20.0), Face::Text(label), label, Some(on))
                .clicked()
            {
                lib.radio = view.is_none();
                lib.query.view = view.unwrap_or(lib.query.view);
                lib.settings = false;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if icons::classic_button(
                ui,
                vec2(52.0, 20.0),
                Face::Text(lang::t().options),
                lang::t().options_name,
                Some(lib.settings),
            )
            .on_hover_text(lang::t().options_hint)
            .clicked()
            {
                lib.settings = !lib.settings;
            }
            if lib.shows_radio() {
                let label = lang::t().add_station;
                let size = vec2(96.0, 20.0);
                let add = icons::classic_button(ui, size, Face::Text(label), label, None)
                    .on_hover_text(lang::t().add_station_hint);
                if add.clicked() {
                    lib.station_form = Some(radio_view::Form::default());
                }
            } else if lib.query.view == View::Tracks && !lib.settings {
                egui::ComboBox::from_id_salt("lama-library-sort")
                    .selected_text(lib.query.sort.label())
                    .width(92.0)
                    .show_ui(ui, |ui| {
                        for sort in Sort::ALL {
                            ui.selectable_value(&mut lib.query.sort, sort, sort.label());
                        }
                    })
                    .response
                    .on_hover_text(lang::t().sorting);
            }
        });
    });
}

fn list(ui: &mut egui::Ui, s: &mut State, snap: &Snapshot, actions: &mut Vec<Action>) {
    let current = s.queue.current_entry().map(|e| e.path.clone());
    let (ctrl, shift) = chrome::ctrl_shift(ui);
    let dragging = s.library_ui.drag.is_some();
    let mut choice: Option<Choice> = None;
    let mut toggle: Option<PathBuf> = None;
    let mut click: Option<usize> = None;
    let mut start_drag: Option<PathBuf> = None;
    let roots = &s.library_config.roots;
    let recent = &s.playlists;
    let lib = &mut s.library_ui;

    // Ctrl+A: every row (in the search field it selects the text instead).
    if !ui.ctx().text_edit_focused() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
        lib.selected = snap.rows.iter().map(|r| row_key(snap, r)).collect();
    }

    if snap.loaded && snap.rows.is_empty() {
        let text = if lib.query.text.trim().is_empty() {
            lang::t().nothing_yet
        } else {
            lang::t().no_match
        };
        ui.label(RichText::new(text).color(UNAVAILABLE));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        ROW_H,
        snap.rows.len(),
        |ui, range| {
            for i in range {
                let row = &snap.rows[i];
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), ROW_H),
                    Sense::click_and_drag(),
                );
                let (key, depth) = match row {
                    Row::Track { index, depth } => {
                        (snap.tracks[*index as usize].path.clone(), *depth)
                    }
                    Row::Folder { path, depth, .. } => (path.clone(), *depth),
                };
                let selected = lib.selected.contains(&key);
                let painter = ui.painter();
                if selected || (!dragging && resp.hovered()) {
                    painter.rect_filled(rect, CornerRadius::ZERO, SELECTION);
                }
                let x = rect.left() + 2.0 + f32::from(depth) * INDENT;
                match row {
                    Row::Track { index, .. } => {
                        let t = &snap.tracks[*index as usize];
                        let color = if t.greyed() {
                            UNAVAILABLE
                        } else if current.as_ref() == Some(&t.path) {
                            CURRENT
                        } else {
                            GREEN
                        };
                        let right = t.duration.map(mmss).unwrap_or_default();
                        painter.text(
                            pos2(rect.right() - 2.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            &right,
                            FontId::monospace(12.0),
                            color,
                        );
                        let right_w = if right.is_empty() { 0.0 } else { 40.0 };
                        let text_rect = Rect::from_min_max(
                            pos2(x, rect.top()),
                            pos2(rect.right() - right_w, rect.bottom()),
                        );
                        row_text(painter, text_rect, t.display_title(), color);
                    }
                    Row::Folder {
                        path,
                        count,
                        expanded,
                        ..
                    } => {
                        triangle(painter, pos2(x + 5.0, rect.center().y), *expanded);
                        let name = if depth == 0 {
                            path.to_string_lossy().into_owned()
                        } else {
                            path.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        };
                        let count_text = count.to_string();
                        painter.text(
                            pos2(rect.right() - 2.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            &count_text,
                            FontId::monospace(11.0),
                            GRIP,
                        );
                        let text_rect = Rect::from_min_max(
                            pos2(x + 14.0, rect.top()),
                            pos2(rect.right() - 44.0, rect.bottom()),
                        );
                        row_text(painter, text_rect, name, GREEN);
                    }
                }

                let is_folder = matches!(row, Row::Folder { .. });
                if resp.clicked() {
                    let on_triangle = resp.interact_pointer_pos().is_some_and(|p| p.x < x + 14.0);
                    if is_folder && on_triangle && !ctrl && !shift {
                        toggle = Some(key.clone());
                    }
                    click = Some(i);
                }
                if resp.double_clicked() {
                    if is_folder {
                        toggle = Some(key.clone());
                    } else {
                        lib.selected = HashSet::from([key.clone()]);
                        choice = Some(Choice::Add(Placement::EndAndPlay));
                    }
                }
                if resp.drag_started() {
                    start_drag = Some(key.clone());
                }
                if resp.secondary_clicked() && !lib.selected.contains(&key) {
                    lib.selected = HashSet::from([key.clone()]);
                    lib.anchor = Some(key.clone());
                }
                let resp = if !dragging && let Row::Track { index, .. } = row {
                    let t = &snap.tracks[*index as usize];
                    resp.on_hover_ui_at_pointer(|ui| track_tooltip(ui, t))
                } else {
                    resp
                };
                resp.context_menu(|ui| {
                    for (label, place) in [
                        (lang::t().play, Placement::EndAndPlay),
                        (lang::t().add_at_end, Placement::End),
                        (lang::t().play_next, Placement::Next),
                    ] {
                        if ui.button(label).clicked() {
                            choice = Some(Choice::Add(place));
                            ui.close();
                        }
                    }
                    if let Some(file) = playlists::add_menu(ui, recent) {
                        choice = Some(Choice::AddToPlaylist(file));
                    }
                    ui.separator();
                    if ui.button(lang::t().show_in_explorer).clicked() {
                        choice = Some(Choice::ShowInExplorer(key.clone()));
                        ui.close();
                    }
                    if is_folder {
                        if roots.contains(&key) {
                            if ui.button(lang::t().remove_folder).clicked() {
                                choice = Some(Choice::RemoveRoot(key.clone()));
                                ui.close();
                            }
                        } else if ui
                            .button(lang::t().skip_folder)
                            .on_hover_text(lang::t().skip_folder_hint)
                            .clicked()
                        {
                            choice = Some(Choice::Exclude(key.clone()));
                            ui.close();
                        }
                    }
                });
            }
        },
    );

    if let Some(i) = click {
        pick(
            &mut lib.selected,
            &mut lib.anchor,
            i,
            snap.rows.len(),
            |i| row_key(snap, &snap.rows[i]),
            (ctrl, shift),
        );
    }
    if let Some(folder) = toggle
        && !lib.query.expanded.remove(&folder)
    {
        lib.query.expanded.insert(folder);
    }
    if let Some(key) = start_drag {
        if !lib.selected.contains(&key) {
            lib.selected = HashSet::from([key.clone()]);
            lib.anchor = Some(key);
        }
        let tracks = selected_tracks(snap, &lib.selected);
        if !tracks.is_empty() {
            lib.drag = Some(tracks.iter().map(|t| t.to_entry()).collect());
        }
    }
    match choice {
        Some(Choice::Add(place)) => {
            let entries: Vec<_> = selected_tracks(snap, &lib.selected)
                .iter()
                .map(|t| t.to_entry())
                .collect();
            if !entries.is_empty() {
                actions.push(Action::Insert(entries, place));
            }
        }
        Some(Choice::AddToPlaylist(file)) => {
            let entries: Vec<_> = selected_tracks(snap, &lib.selected)
                .iter()
                .map(|t| t.to_entry())
                .collect();
            if !entries.is_empty() {
                actions.push(Action::Playlist(playlists::Request::Add(entries, file)));
            }
        }
        Some(Choice::ShowInExplorer(path)) => show_in_explorer(&path),
        Some(Choice::Exclude(path)) => {
            s.library_config.exclude(path);
            s.library_config_changed();
        }
        Some(Choice::RemoveRoot(path)) => {
            s.library_config.remove_root(&path);
            s.library_config_changed();
        }
        None => {}
    }
}

/// A click on row `i`: only this one, Ctrl = this one too (or not any more),
/// Shift = everything from the last one clicked.
pub(super) fn pick(
    selected: &mut HashSet<PathBuf>,
    anchor: &mut Option<PathBuf>,
    i: usize,
    rows: usize,
    key: impl Fn(usize) -> PathBuf,
    (ctrl, shift): (bool, bool),
) {
    let start = anchor
        .as_ref()
        .filter(|_| shift && !ctrl)
        .and_then(|a| (0..rows).find(|&r| &key(r) == a));
    if let Some(a) = start {
        *selected = (a.min(i)..=a.max(i)).map(key).collect();
        return;
    }
    let key = key(i);
    if !ctrl {
        *selected = HashSet::from([key.clone()]);
    } else if !selected.remove(&key) {
        selected.insert(key.clone());
    }
    *anchor = Some(key);
}

pub(super) fn row_text(painter: &egui::Painter, rect: Rect, text: String, color: Color32) {
    let galley = painter.layout_no_wrap(text, FontId::proportional(13.0), color);
    painter.with_clip_rect(rect).galley(
        pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

fn triangle(painter: &egui::Painter, c: egui::Pos2, open: bool) {
    let points = if open {
        vec![
            c + vec2(-4.0, -2.0),
            c + vec2(4.0, -2.0),
            c + vec2(0.0, 3.0),
        ]
    } else {
        vec![
            c + vec2(-2.0, -4.0),
            c + vec2(-2.0, 4.0),
            c + vec2(3.0, 0.0),
        ]
    };
    painter.add(Shape::convex_polygon(points, GREEN, Stroke::NONE));
}

fn track_tooltip(ui: &mut egui::Ui, t: &Track) {
    ui.label(t.display_title());
    if let Some(album) = &t.album {
        ui.label(lang::album(album));
    }
    ui.label(RichText::new(t.path.to_string_lossy()).size(11.0));
    if t.missing {
        ui.label(lang::t().unreachable);
    } else if t.unreadable {
        ui.label(lang::t().unreadable);
    }
}

fn row_key(snap: &Snapshot, row: &Row) -> PathBuf {
    match row {
        Row::Track { index, .. } => snap.tracks[*index as usize].path.clone(),
        Row::Folder { path, .. } => path.clone(),
    }
}

/// Selected tracks and the content of selected folders, in list order,
/// without duplicates and without greyed-out files.
fn selected_tracks(snap: &Snapshot, selected: &HashSet<PathBuf>) -> Vec<Arc<Track>> {
    let mut out = if snap.query.view == View::Folders {
        library::tracks_in_folders(snap, selected)
    } else {
        snap.rows
            .iter()
            .filter_map(|row| match row {
                Row::Track { index, .. } => Some(&snap.tracks[*index as usize]),
                Row::Folder { .. } => None,
            })
            .filter(|t| selected.contains(&t.path))
            .cloned()
            .collect()
    };
    out.retain(|t| !t.greyed());
    out
}

fn show_in_explorer(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
    }
}

/// Folders, exclusions, minimum length.
fn settings(ui: &mut egui::Ui, s: &mut State, state: &StateRef) {
    let mut changed = false;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.label(lang::t().music_folders);
            let mut remove = None;
            for root in &s.library_config.roots {
                ui.horizontal(|ui| {
                    if ui.small_button(lang::t().remove).clicked() {
                        remove = Some(root.clone());
                    }
                    path_label(ui, root);
                });
            }
            if s.library_config.roots.is_empty() {
                ui.label(RichText::new(lang::t().none).color(UNAVAILABLE));
            }
            if let Some(r) = remove {
                s.library_config.remove_root(&r);
                changed = true;
            }
            ui.horizontal(|ui| {
                let picking = s.library_ui.picking;
                if ui
                    .add_enabled(!picking, egui::Button::new(lang::t().add_folder))
                    .clicked()
                {
                    s.library_ui.picking = true;
                    pick_folder(ui.ctx(), state);
                }
                ui.label(RichText::new(lang::t().or_drop_it).color(UNAVAILABLE));
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.label(lang::t().skip_shorter);
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut s.library_config.min_secs)
                            .range(0..=600)
                            .suffix(" s"),
                    )
                    .changed();
            });

            if !s.library_config.excluded.is_empty() {
                ui.separator();
                ui.label(lang::t().skipped_folders);
                let mut include = None;
                for dir in &s.library_config.excluded {
                    ui.horizontal(|ui| {
                        if ui.small_button(lang::t().bring_back).clicked() {
                            include = Some(dir.clone());
                        }
                        path_label(ui, dir);
                    });
                }
                if let Some(d) = include {
                    s.library_config.include(&d);
                    changed = true;
                }
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button(lang::t().rescan)
                    .on_hover_text(lang::t().rescan_hint)
                    .clicked()
                    && let Some(l) = &s.library
                {
                    l.rescan();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang::t().done).clicked() {
                        s.library_ui.settings = false;
                    }
                });
            });
        });
    if changed {
        s.library_config_changed();
    }
}

/// A path cut to the width of the window (a longer one would push the
/// buttons below out of it); the whole one is in the tooltip.
fn path_label(ui: &mut egui::Ui, path: &Path) {
    let text = path.to_string_lossy();
    ui.add(egui::Label::new(text.as_ref()).truncate())
        .on_hover_text(text);
}

/// The folder dialog blocks its thread, so it gets one of its own.
fn pick_folder(ctx: &egui::Context, state: &StateRef) {
    let (ctx, state) = (ctx.clone(), state.clone());
    std::thread::spawn(move || {
        #[cfg(windows)]
        let dir = crate::win32::pick_folder(lang::t().pick_folder);
        #[cfg(not(windows))]
        let dir: Option<PathBuf> = None;
        let mut s = state.lock().unwrap();
        s.library_ui.picking = false;
        if let Some(d) = dir {
            s.actions.push(Action::LibraryAddFolders(vec![d]));
        }
        drop(s);
        ctx.request_repaint_of(ViewportId::ROOT);
        ctx.request_repaint_of(Win::Library.id());
    });
}

fn status_line(ui: &egui::Ui, s: &State, snap: &Snapshot, list: Rect) {
    let note = s.current_note(ui.ctx());
    let color = if note.is_some_and(|n| n.error) {
        ERROR
    } else {
        GRIP
    };
    let text = if let Some(n) = note {
        n.text.clone()
    } else if s.library_ui.shows_radio() {
        lang::stations(s.stations.len())
    } else if !snap.loaded {
        lang::t().loading.to_owned()
    } else {
        match snap.scan {
            Scan::Walking { files } => lang::scanning(files),
            Scan::Tagging { done, total } if total > 0 => lang::reading_tags(done, total),
            _ if s.library_config.roots.is_empty() => String::new(),
            _ if !snap.query.text.trim().is_empty() => lang::found(snap.shown),
            _ => lang::tracks(snap.shown),
        }
    };
    ui.painter().text(
        pos2(list.left() + 2.0, list.bottom() + STATUS_H / 2.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(11.0),
        color,
    );
}

/// Dragging tracks out of the library: the playlist shows where they would
/// land; letting go over it (or over the player) adds them to the queue.
fn drag_and_drop(
    ctx: &egui::Context,
    s: &mut State,
    layout: &LayoutRef,
    actions: &mut Vec<Action>,
) {
    if s.library_ui.drag.is_none() {
        return;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    // Its drop line follows the cursor.
    ctx.request_repaint_of(Win::Playlist.id());
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let entries = s.library_ui.drag.take().unwrap_or_default();
    let station_slot = s.library_ui.station_slot.take();
    let Some(cursor) = chrome::cursor_points(ctx) else {
        return;
    };
    let place = {
        let l = layout.lock().unwrap();
        let playlist_open = l.is_open(Win::Playlist);
        if let Some(slot) = s
            .playlist_geom
            .filter(|_| playlist_open)
            .and_then(|g| g.slot(cursor))
        {
            Some(Placement::At(slot.0))
        } else if (playlist_open && l.rect(Win::Playlist).contains(cursor))
            || l.rect(Win::Player).contains(cursor)
        {
            Some(Placement::End)
        } else {
            None
        }
    };
    if let Some(place) = place {
        actions.push(Action::Insert(entries, place));
    } else if let Some(to) = station_slot {
        stations::move_to(&mut s.stations, &s.library_ui.selected, to);
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_select_rows() {
        let key = |i: usize| PathBuf::from(i.to_string());
        let (mut selected, mut anchor) = (HashSet::new(), None);
        let mut click = |i, ctrl, shift| {
            pick(&mut selected, &mut anchor, i, 9, key, (ctrl, shift));
            let mut rows: Vec<_> = selected.iter().map(|p| p.to_string_lossy()).collect();
            rows.sort();
            rows.concat()
        };
        assert_eq!(click(5, false, true), "5");
        assert_eq!(click(3, false, true), "345");
        assert_eq!(click(7, false, true), "567");
        assert_eq!(click(1, true, false), "1567");
        assert_eq!(click(6, true, false), "157");
        assert_eq!(click(2, false, false), "2");
    }

    #[test]
    fn escape_clears_the_search() {
        let mut s = State::new();
        let ctx = egui::Context::default();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut texts = Vec::new();
        for event in [
            key(Key::Tab),
            egui::Event::Text("abba".into()),
            key(Key::Escape),
        ] {
            let input = egui::RawInput {
                events: vec![event],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| top_bar(ui, &mut s));
            out.textures_delta.clear();
            texts.push(s.library_ui.query.text.clone());
        }
        assert_eq!(texts, ["", "abba", ""]);
    }

    #[test]
    fn a_long_path_does_not_widen_the_options() {
        let path = PathBuf::from(r"D:\Muzyka\".to_owned() + &"bardzo długi folder ".repeat(20));
        let mut widths = Vec::new();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for cut in [false, true] {
                let place = Rect::from_min_size(ui.max_rect().min, vec2(300.0, 200.0));
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place));
                ui.horizontal(|ui| {
                    let _ = ui.small_button("Usuń");
                    if cut {
                        path_label(ui, &path);
                    } else {
                        ui.label(path.to_string_lossy());
                    }
                });
                widths.push(ui.min_rect().width());
            }
        });
        out.textures_delta.clear();
        assert!(widths[0] > 300.0, "the test sees the problem: {widths:?}");
        assert!(widths[1] <= 300.0, "{widths:?}");
    }
}
