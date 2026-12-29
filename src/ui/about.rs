// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! "About": who made Lama and what it is made of (SPEC section 14). A page
//! of the settings menu; its texts are the files Lama is shipped with, so
//! they stay in English.

use std::path::PathBuf;
use std::sync::LazyLock;

use eframe::egui::{self, vec2};

use crate::app::Action;
use crate::lang;

const NOTICE: &str = include_str!("../../NOTICE");
/// Written by tools/licenses.py.
const COMPONENTS: &str = include_str!("../../licenses/components.txt");

/// assets/logo/lama_logo.png, made smaller; not compressed, so that no image
/// decoder is needed.
const LOGO: &[u8] = include_bytes!("../../assets/logo/lama_logo_256.rgba");
const LOGO_SIZE: usize = 256;

/// The authors (one per line) and the rest of NOTICE.
static TEXTS: LazyLock<(String, String)> = LazyLock::new(|| {
    let notice = NOTICE.replace("\r\n", "\n");
    let (authors, rest) = notice.split_once("\n\n").unwrap_or((&notice, ""));
    // The first line is the name, shown on its own with the version.
    let authors = authors.split_once('\n').map_or("", |(_, a)| a);
    (authors.to_owned(), unwrap_lines(rest))
});

/// Joins the lines of each paragraph: the window is narrower than the file.
fn unwrap_lines(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if line.starts_with("---") {
            // The underline of a heading, which keeps a line of its own.
            out.push('\n');
        } else if line.is_empty() {
            out.push_str("\n\n");
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push(' ');
            }
            out.push_str(line.trim());
        }
    }
    out
}

/// The license texts shipped next to the program.
pub fn licenses_folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("licenses")).filter(|d| d.is_dir())
}

fn logo(ui: &egui::Ui) -> egui::TextureHandle {
    let id = egui::Id::unique("about: logo");
    if let Some(logo) = ui.data(|d| d.get_temp(id)) {
        return logo;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([LOGO_SIZE; 2], LOGO);
    let logo = ui.ctx().load_texture("about", image, Default::default());
    ui.data_mut(|d| d.insert_temp(id, logo.clone()));
    logo
}

pub fn show(ui: &mut egui::Ui, ready: bool) -> Option<Action> {
    let t = lang::t();
    let (authors, notice) = &*TEXTS;
    let mut chosen = None;
    ui.set_min_width(ui.max_rect().width());
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.add(egui::Image::new(&logo(ui)).fit_to_exact_size(vec2(128.0, 128.0)));
            ui.vertical(|ui| {
                ui.heading(format!("Lama {}", crate::VERSION));
                ui.label(authors);
                if ui.button(t.license_texts).clicked() && ready {
                    chosen = Some(Action::ShowLicenses);
                    ui.close();
                }
            });
        });
        ui.separator();
        // Menus stretch what is in them, lines of text included.
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.label(notice);
            ui.separator();
            ui.label(COMPONENTS.trim_end());
        });
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authors_are_named_and_paragraphs_joined() {
        let (authors, notice) = &*TEXTS;
        assert!(authors.starts_with("Made by Xan & Claude.\nCopyright 2026 Xanetis."));
        assert!(notice.contains("Third-party components\n"));
        assert!(!notice.contains("---"));
        assert!(notice.contains("must retain this NOTICE file (Apache License 2.0"));
    }

    /// Fails when dependencies change: run tools/licenses.py then.
    #[test]
    fn components_are_those_in_use() {
        let lock = include_str!("../../Cargo.lock").replace("\r\n", "\n");
        for line in COMPONENTS.lines() {
            let (package, license) = line.split_once(": ").unwrap();
            let (name, version) = package.split_once(' ').unwrap();
            let entry = format!("name = \"{name}\"\nversion = \"{version}\"\n");
            assert!(lock.contains(&entry), "{package} is not in Cargo.lock");
            assert!(!license.is_empty());
        }
        // The direct dependencies, to notice a new one.
        let toml = include_str!("../../Cargo.toml").replace("\r\n", "\n");
        let table = toml.split("\n[dependencies]\n").nth(1).unwrap();
        for line in table.lines().take_while(|l| !l.starts_with('[')) {
            if let Some((name, _)) = line.split_once(" = ")
                && !name.starts_with([' ', '#'])
            {
                let listed = COMPONENTS
                    .lines()
                    .any(|c| c.starts_with(&format!("{name} ")));
                assert!(listed, "{name} is not in licenses/components.txt");
            }
        }
    }
}
