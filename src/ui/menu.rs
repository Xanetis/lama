// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The settings (SPEC section 10): a menu behind the button in the player's
//! title bar, as in Winamp, rather than a fifth window.

use eframe::egui;

use crate::app::Action;
use crate::audio::devices::OutputDevice;
use crate::lang::{self, Lang};
use crate::ui::about;
use crate::ui::chrome::{DEFAULT_SNAP, SCALES};

/// Distances offered for window snapping, in points. 0: windows do not snap.
pub const SNAPS: [f32; 6] = [0.0, 10.0, 15.0, DEFAULT_SNAP, 22.0, 30.0];

/// What the menu shows besides the language.
pub struct Now {
    pub scale: f32,
    pub snap: f32,
    /// Devices that can play; empty while Windows is being asked.
    pub devices: Vec<OutputDevice>,
    /// Id of the chosen one.
    pub device: Option<String>,
}

/// What the menu can show in place of its items.
#[derive(Clone, Copy)]
enum Page {
    Devices,
    About,
}

/// The page shown now, and since when (egui time).
fn page() -> egui::Id {
    egui::Id::unique("settings menu: page")
}

fn turn_to(ui: &egui::Ui, to: Page) {
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| d.insert_temp(page(), (to, now)));
    ui.ctx().request_repaint();
}

/// Call when the menu opens: it starts with its items.
pub fn opened(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<(Page, f64)>(page()));
}

/// The playback devices, one of them chosen.
fn devices(ui: &mut egui::Ui, now: &Now, ready: bool) -> Option<Action> {
    let t = lang::t();
    let mut chosen = None;
    if now.devices.is_empty() {
        ui.weak(t.loading);
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for d in &now.devices {
            let mut label = d.choice.name.clone();
            if d.default {
                label = format!("{label} {}", t.default_device);
            }
            let on = now.device.as_ref() == Some(&d.choice.id);
            if ui.radio(on, label).clicked() && ready {
                chosen = Some(Action::Device(d.choice.clone()));
                ui.close();
            }
        }
    });
    chosen
}

/// The menu's items, with what is set now marked. Six at most: more would
/// not fit in the player's window.
pub fn settings(ui: &mut egui::Ui, now: &Now) -> Option<Action> {
    if let Some((page, since)) = ui.data(|d| d.get_temp::<(Page, f64)>(page())) {
        // The second half of a double click must not pick anything.
        let ready = ui.input(|i| i.time) - since > 0.4;
        ui.set_max_width(ui.ctx().content_rect().width() - 24.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        return match page {
            Page::Devices => devices(ui, now, ready),
            Page::About => about::show(ui, ready),
        };
    }
    let (scale, snap) = (now.scale, now.snap);
    let t = lang::t();
    let mut chosen = None;
    let mut pick = |ui: &egui::Ui, action: Action| {
        chosen = Some(action);
        ui.close();
    };
    // Not a submenu: device names are as wide as the window, so it would
    // open right under the cursor and the click would pick a device.
    if ui.button(format!("{}…", t.device)).clicked() {
        turn_to(ui, Page::Devices);
    }
    ui.menu_button(t.scale, |ui| {
        for s in SCALES {
            let label = format!("{}%", s * 100.0);
            if ui.radio(s == scale, label).clicked() {
                pick(ui, Action::Scale(s));
            }
        }
    });
    ui.menu_button(t.snapping, |ui| {
        for s in SNAPS {
            let label = if s == 0.0 {
                t.snapping_off.to_owned()
            } else {
                format!("{s} px")
            };
            if ui.radio(s == snap, label).clicked() {
                pick(ui, Action::Snapping(s));
            }
        }
    });
    ui.menu_button(t.language, |ui| {
        for l in Lang::ALL {
            if ui.radio(l == lang::current(), l.name()).clicked() {
                pick(ui, Action::Language(l));
            }
        }
    });
    if ui.button(t.library_folders).clicked() {
        pick(ui, Action::LibraryFolders);
    }
    ui.menu_button(t.more, |ui| {
        let reset = egui::Button::new(t.reset_layout).shortcut_text("Ctrl+0");
        if ui.add(reset).clicked() {
            pick(ui, Action::ResetLayout);
        }
        if ui.button(t.save_backup).clicked() {
            pick(ui, Action::SaveBackup);
        }
        if ui.button(t.restore_backup).clicked() {
            pick(ui, Action::RestoreBackup);
        }
        if ui.button(t.show_logs).clicked() {
            pick(ui, Action::ShowLogs);
        }
        if ui.button(t.about).clicked() {
            turn_to(ui, Page::About);
        }
    });
    chosen
}
