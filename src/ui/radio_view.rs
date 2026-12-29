// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The "Radio" tab of the library window: the user's own stations.

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{
    self, CornerRadius, Key, Rect, RichText, Sense, Stroke, ViewportId, pos2, vec2,
};

use crate::app::{Action, Placement, State};
use crate::audio::remote::without_secrets;
use crate::lang;
use crate::library;
use crate::playlist;
use crate::queue::Entry;
use crate::stations::{self, Station};
use crate::ui::chrome::{self, Win};
use crate::ui::library_view::{ROW_H, pick, row_text};
use crate::ui::playlists;
use crate::ui::theme::{CURRENT, GREEN, SELECTION, UNAVAILABLE};

/// The fields for a new station, or for changing one.
#[derive(Clone, Debug, Default)]
pub struct Form {
    /// The station being changed (none: a new one).
    station: Option<PathBuf>,
    address: String,
    name: String,
    /// Shown already, so the focus is the user's.
    open: bool,
}

impl Form {
    fn of(station: &Station) -> Self {
        Self {
            station: Some(station.address.clone()),
            address: station.address.to_string_lossy().into_owned(),
            name: station.name.clone().unwrap_or_default(),
            open: false,
        }
    }
}

enum Choice {
    /// In the menu: the selected stations into the queue.
    Add(Placement),
    AddToPlaylist(Option<PathBuf>),
    Change(PathBuf),
    Remove,
}

pub fn content(ui: &mut egui::Ui, s: &mut State, actions: &mut Vec<Action>) {
    if let Some(open) = s.library_ui.station_form.take() {
        s.library_ui.station_form = form(ui, s, open);
        ui.separator();
    }
    if s.stations.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new(lang::t().radio_empty).color(UNAVAILABLE));
        return;
    }
    list(ui, s, actions);
}

/// Returns the form while it stays open.
fn form(ui: &mut egui::Ui, s: &mut State, mut form: Form) -> Option<Form> {
    let address = playlist::typed_address(&form.address);
    // Green once it is an address.
    let color = if address.is_some() { GREEN } else { CURRENT };
    let field = ui.add(
        egui::TextEdit::singleline(&mut form.address)
            .hint_text(lang::t().station_address)
            .text_color(color)
            .desired_width(f32::INFINITY),
    );
    let name = ui.add(
        egui::TextEdit::singleline(&mut form.name)
            .hint_text(lang::t().station_name)
            .desired_width(f32::INFINITY),
    );
    if !std::mem::replace(&mut form.open, true) {
        // A new station begins with its address, a known one with its name.
        let first = if form.station.is_some() {
            &name
        } else {
            &field
        };
        first.request_focus();
    }
    let (save, cancel) = ui
        .horizontal(|ui| {
            let save = ui.add_enabled(address.is_some(), egui::Button::new(lang::t().save));
            (save.clicked(), ui.button(lang::t().cancel).clicked())
        })
        .inner;
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    // Not those meant for the search field.
    let ours = field.lost_focus() || name.lost_focus();
    if cancel || (escape && (ours || !ui.ctx().text_edit_focused())) {
        return None;
    }
    // Typed in this very frame, maybe.
    let address = playlist::typed_address(&form.address);
    if (save || (enter && ours))
        && let Some(address) = address
    {
        let name = form.name.trim();
        let station = Station {
            name: (!name.is_empty()).then(|| name.to_owned()),
            address,
        };
        if !s.save_station(form.station.as_deref(), station) {
            s.set_note(lang::t().station_exists.to_owned(), true);
            return Some(form);
        }
        ui.ctx().request_repaint_of(ViewportId::ROOT);
        ui.ctx().request_repaint_of(Win::Playlist.id());
        return None;
    }
    Some(form)
}

impl State {
    /// Adds a station, or changes the one at `old`. Not if another one has
    /// the same address.
    fn save_station(&mut self, old: Option<&std::path::Path>, station: Station) -> bool {
        let Some(old) = old else {
            let added = stations::add(&mut self.stations, station);
            if added {
                self.library_ui.query.text.clear();
            }
            return added;
        };
        if !stations::change(&mut self.stations, old, station.clone()) {
            return false;
        }
        // The queue shows the new name too.
        if station.name.is_some() {
            for i in 0..self.queue.len() {
                if let Some(e) = self.queue.entry_mut(i)
                    && e.path == station.address
                {
                    e.title = station.name.clone();
                    e.artist = None;
                    self.queue_version += 1;
                }
            }
        }
        true
    }
}

fn list(ui: &mut egui::Ui, s: &mut State, actions: &mut Vec<Action>) {
    let current = s.queue.current_entry().map(|e| e.path.clone());
    let (ctrl, shift) = chrome::ctrl_shift(ui);
    let State {
        stations,
        library_ui: lib,
        playlists: recent,
        ..
    } = s;
    let filter = library::fold(lib.query.text.trim());
    let shown: Vec<Station> = stations
        .iter()
        .filter(|s| filter.is_empty() || library::fold(&s.title()).contains(&filter))
        .cloned()
        .collect();
    let typing = ui.ctx().text_edit_focused();
    if !typing && ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
        lib.selected = shown.iter().map(|s| s.address.clone()).collect();
    }
    if shown.is_empty() {
        ui.label(RichText::new(lang::t().no_match).color(UNAVAILABLE));
        return;
    }

    let mut choice = None;
    if !typing && ui.input(|i| i.key_pressed(Key::Delete)) {
        choice = Some(Choice::Remove);
    }
    let mut click = None;
    let mut start_drag = None;
    let dragging = lib.drag.is_some();
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
    let area = ui.available_rect_before_wrap();
    let mut bottom = area.top();
    // Where a drag would put the stations: slot and the y of its line.
    let mut slot = None;
    egui::ScrollArea::vertical()
        .id_salt("lama-radio")
        .auto_shrink(false)
        .show_rows(ui, ROW_H, shown.len(), |ui, range| {
            // Near the top or bottom edge while dragging: scroll along.
            if dragging && let Some(p) = pointer.filter(|p| area.contains(*p)) {
                let clip = ui.clip_rect();
                let by = if p.y < clip.top() + ROW_H {
                    ROW_H / 3.0
                } else if p.y > clip.bottom() - ROW_H {
                    -ROW_H / 3.0
                } else {
                    0.0
                };
                if by != 0.0 {
                    ui.scroll_with_delta(vec2(0.0, by));
                    ui.ctx().request_repaint();
                }
            }
            for i in range {
                let station = &shown[i];
                let key = &station.address;
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), ROW_H),
                    Sense::click_and_drag(),
                );
                bottom = rect.bottom();
                if let Some(p) = pointer
                    && rect.y_range().contains(p.y)
                {
                    slot = Some(if p.y < rect.center().y {
                        (i, rect.top())
                    } else {
                        (i + 1, rect.bottom())
                    });
                }
                if lib.selected.contains(key) || (!dragging && resp.hovered()) {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::ZERO, SELECTION);
                }
                let color = if current.as_ref() == Some(key) {
                    CURRENT
                } else {
                    GREEN
                };
                let text = Rect::from_min_max(pos2(rect.left() + 2.0, rect.top()), rect.max);
                row_text(ui.painter(), text, station.title(), color);

                if resp.clicked() {
                    click = Some(i);
                }
                if resp.double_clicked() {
                    actions.push(Action::PlayStation(station.entry()));
                }
                if resp.drag_started() {
                    start_drag = Some(key.clone());
                }
                if resp.secondary_clicked() && !lib.selected.contains(key) {
                    lib.selected = HashSet::from([key.clone()]);
                    lib.anchor = Some(key.clone());
                }
                let resp = if dragging {
                    resp
                } else {
                    resp.on_hover_ui_at_pointer(|ui| {
                        ui.label(station.title());
                        let address = without_secrets(&key.to_string_lossy());
                        ui.label(RichText::new(address).size(11.0));
                    })
                };
                resp.context_menu(|ui| {
                    if let Some(c) = menu(ui, station, &lib.selected, &shown, recent) {
                        choice = Some(c);
                    }
                });
            }
        });

    if let Some(i) = click {
        let key = |i: usize| shown[i].address.clone();
        pick(
            &mut lib.selected,
            &mut lib.anchor,
            i,
            shown.len(),
            key,
            (ctrl, shift),
        );
    }
    if let Some(key) = start_drag {
        if !lib.selected.contains(&key) {
            lib.selected = HashSet::from([key.clone()]);
            lib.anchor = Some(key);
        }
        lib.drag = Some(entries(&shown, &lib.selected));
    }

    // Within the list a drag changes the order (a filtered list has none);
    // over the playlist it is like any other track (`drag_and_drop`).
    lib.station_slot = None;
    if dragging
        && filter.is_empty()
        && let Some(p) = pointer.filter(|p| area.contains(*p))
    {
        let (to, y) = match slot {
            Some(slot) => slot,
            None if p.y >= bottom => (shown.len(), bottom),
            None => return,
        };
        ui.painter()
            .hline(area.x_range(), y, Stroke::new(2.0, GREEN));
        lib.station_slot = Some(to);
    }

    match choice {
        Some(Choice::Add(place)) => {
            let mut chosen = entries(&shown, &lib.selected);
            actions.push(if place == Placement::EndAndPlay && chosen.len() == 1 {
                Action::PlayStation(chosen.remove(0))
            } else {
                Action::Insert(chosen, place)
            });
        }
        Some(Choice::AddToPlaylist(file)) => {
            let chosen = entries(&shown, &lib.selected);
            actions.push(Action::Playlist(playlists::Request::Add(chosen, file)));
        }
        Some(Choice::Change(address)) => {
            let station = stations.iter().find(|s| s.address == address);
            lib.station_form = station.map(Form::of);
        }
        Some(Choice::Remove) => {
            // Only what is seen: not what the search hides.
            let gone: HashSet<_> = entries(&shown, &lib.selected)
                .into_iter()
                .map(|e| e.path)
                .collect();
            stations.retain(|s| !gone.contains(&s.address));
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        None => {}
    }
}

fn entries(shown: &[Station], chosen: &HashSet<PathBuf>) -> Vec<Entry> {
    let chosen = shown.iter().filter(|s| chosen.contains(&s.address));
    chosen.map(Station::entry).collect()
}

fn menu(
    ui: &mut egui::Ui,
    station: &Station,
    selected: &HashSet<PathBuf>,
    shown: &[Station],
    recent: &[PathBuf],
) -> Option<Choice> {
    let mut choice = None;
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
    if ui.button(lang::t().change_station).clicked() {
        choice = Some(Choice::Change(station.address.clone()));
        ui.close();
    }
    let count = entries(shown, selected).len();
    let label = if count > 1 {
        lang::remove_selected(count)
    } else {
        lang::t().remove_station.to_owned()
    };
    if ui.button(label).clicked() {
        choice = Some(Choice::Remove);
        ui.close();
    }
    choice
}
