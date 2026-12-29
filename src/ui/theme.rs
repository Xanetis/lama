// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Graphite and green, like the Android player (SPEC section 10). The values
//! are proposals to tune on a live screen.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};

pub const BG: Color32 = Color32::from_rgb(0x1C, 0x1D, 0x22);
pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x27, 0x2E);
pub const BUTTON: Color32 = Color32::from_rgb(0x4A, 0x4B, 0x54);
pub const ICON: Color32 = Color32::from_rgb(0x17, 0x18, 0x1C);
/// Classic bevelled buttons, as on Android (`btn_classic`).
pub const BUTTON_FACE: Color32 = Color32::from_rgb(0x70, 0x71, 0x7A);
pub const BUTTON_PRESSED: Color32 = Color32::from_rgb(0x62, 0x63, 0x6C);
pub const BUTTON_LIGHT: Color32 = Color32::from_rgb(0x9C, 0x9D, 0xA5);
pub const BUTTON_SHADOW: Color32 = Color32::from_rgb(0x45, 0x46, 0x4E);
/// A lit toggle's symbol (shuffle, repeat, window switches): 3.7:1 on the face.
pub const TOGGLE_ON: Color32 = Color32::from_rgb(0x6C, 0xFF, 0x6C);
pub const GREEN: Color32 = Color32::from_rgb(0x00, 0xE0, 0x00);
pub const GRIP: Color32 = Color32::from_rgb(0x00, 0x90, 0x00);
pub const SELECTION: Color32 = Color32::from_rgb(0x0A, 0x1E, 0x5C);
pub const CURRENT: Color32 = Color32::WHITE;
/// Missing or unplayable entries.
pub const UNAVAILABLE: Color32 = Color32::from_rgb(0x5A, 0x5B, 0x63);
pub const ERROR: Color32 = Color32::from_rgb(0xE0, 0x40, 0x40);

/// Arimo (SIL OFL 1.1, `licenses/Arimo-OFL.txt`), built into the exe.
/// Characters it lacks (e.g. Japanese titles) come from system fonts.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "arimo".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/arimo.ttf"
        ))),
    );
    // Arimo's digits all have the same width, so it serves for the clock too.
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, vec!["arimo".to_owned()]);
    }
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = PANEL;
        v.selection.bg_fill = SELECTION;
        v.selection.stroke = Stroke::new(1.0, GREEN);
        // The filled part of sliders uses the selection colour.
        v.slider_trailing_fill = true;
        v.override_text_color = Some(GREEN);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(2);
        }
        v.widgets.inactive.bg_fill = BUTTON;
        v.widgets.inactive.weak_bg_fill = BUTTON;
        v.widgets.hovered.bg_fill = BUTTON;
        v.widgets.hovered.weak_bg_fill = BUTTON;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, GREEN);
        v.widgets.active.bg_fill = SELECTION;
        v.widgets.active.weak_bg_fill = SELECTION;
        // No animations (SPEC section 10). Besides, every animation frame of
        // the playlist, EQ or library window repaints it, and Windows serves
        // those windows' paints before the player's: the visualizer and the
        // clock froze while the cursor crossed the other windows.
        style.animation_time = 0.0;
        // Otherwise the window is drawn without a pause for as long as the
        // mouse moves over anything with a tooltip. Tooltips wait for the
        // mouse to rest all the same.
        style.interaction.show_tooltips_only_when_still = false;
        style.scroll_animation = egui::style::ScrollAnimation::none();
        style.spacing.item_spacing = egui::vec2(4.0, 4.0);
        style.spacing.button_padding = egui::vec2(6.0, 1.0);
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use eframe::egui::{self, Event, RawInput, ViewportId, pos2};

    /// Passes with the mouse moving over a button with a tooltip and then
    /// resting there: how many of the first asked for the next one at once,
    /// and whether the tooltip was shown in the end.
    fn hover(only_when_still: Option<bool>) -> (usize, bool) {
        let ctx = egui::Context::default();
        super::apply(&ctx);
        if let Some(v) = only_when_still {
            ctx.all_styles_mut(|s| s.interaction.show_tooltips_only_when_still = v);
        }
        let mut shown = false;
        let mut pass = |time: f64, event: Option<Event>| {
            let input = RawInput {
                time: Some(time),
                events: event.into_iter().collect(),
                ..Default::default()
            };
            let mut at = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(input, |ui| {
                let r = ui.button("a rather long button to move over");
                at = r.rect;
                shown = false;
                r.on_hover_ui(|_| shown = true);
            });
            out.textures_delta.clear();
            (at, out.viewport_output[&ViewportId::ROOT].repaint_delay)
        };
        let (at, _) = pass(0.0, None);
        pass(0.01, None);
        let mut busy = 0;
        for i in 0..40 {
            let p = pos2(at.left() + 2.0 + i as f32 * 2.0, at.center().y);
            let time = 0.1 + f64::from(i) * 0.02;
            pass(time, Some(Event::PointerMoved(p)));
            // egui always adds one pass after a movement; what does the one
            // after that ask for?
            pass(time + 0.005, None);
            let (_, delay) = pass(time + 0.01, None);
            busy += usize::from(delay < Duration::from_millis(5));
        }
        for i in 0..20 {
            pass(1.0 + f64::from(i) * 0.1, None);
        }
        (busy, shown)
    }

    #[test]
    fn moving_over_a_tooltip_does_not_keep_the_window_busy() {
        let (busy, shown) = hover(None);
        assert!(shown);
        assert_eq!(busy, 0);
        // What it is about, in case egui changes.
        assert!(hover(Some(true)).0 > 20);
    }
}
