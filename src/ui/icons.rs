// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Button icons and the classic bevelled button, taken one to one from the
//! Android player (24 x 24 vector shapes, `res/drawable/ic_*.xml`): plain
//! shapes you can tell apart in the dark, like the keys of an old hi-fi.
//! Drawn as vectors, so they stay sharp at every scale.

use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Response, Sense, Shape, Stroke, Vec2, epaint, vec2,
};

use super::theme::{BUTTON_FACE, BUTTON_LIGHT, BUTTON_PRESSED, BUTTON_SHADOW, ICON, TOGGLE_ON};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
}

/// Maps the 24 x 24 icon grid onto `rect` (centred, square).
struct Grid {
    origin: Pos2,
    unit: f32,
}

impl Grid {
    fn new(rect: Rect) -> Self {
        let side = rect.width().min(rect.height());
        let unit = side / 24.0;
        Self {
            origin: rect.center() - vec2(12.0, 12.0) * unit,
            unit,
        }
    }

    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.unit
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(self.p(x0, y0), self.p(x1, y1))
    }
}

/// Draws `icon` inside `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let g = Grid::new(rect);
    let fill_tri = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        Shape::convex_polygon(
            vec![g.p(a.0, a.1), g.p(b.0, b.1), g.p(c.0, c.1)],
            color,
            Stroke::NONE,
        )
    };
    let fill_rect = |x0, y0, x1, y1| Shape::rect_filled(g.rect(x0, y0, x1, y1), 0.0, color);
    let stroke = Stroke::new(2.0 * g.unit, color);
    let line =
        |pts: &[(f32, f32)]| Shape::line(pts.iter().map(|&(x, y)| g.p(x, y)).collect(), stroke);
    let curve = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
        Shape::CubicBezier(epaint::CubicBezierShape::from_points_stroke(
            [g.p(a.0, a.1), g.p(b.0, b.1), g.p(c.0, c.1), g.p(d.0, d.1)],
            false,
            Color32::TRANSPARENT,
            stroke,
        ))
    };
    // Round line caps, as in the Android drawables.
    let dot = |x: f32, y: f32| Shape::circle_filled(g.p(x, y), g.unit, color);

    let shapes: Vec<Shape> = match icon {
        Icon::Prev => vec![
            fill_rect(4.0, 6.0, 6.2, 18.0),
            fill_tri((13.0, 6.0), (6.8, 12.0), (13.0, 18.0)),
            fill_tri((20.0, 6.0), (13.8, 12.0), (20.0, 18.0)),
        ],
        Icon::Play => vec![fill_tri((8.0, 5.0), (19.0, 12.0), (8.0, 19.0))],
        Icon::Pause => vec![
            fill_rect(6.5, 5.0, 10.5, 19.0),
            fill_rect(13.5, 5.0, 17.5, 19.0),
        ],
        Icon::Stop => vec![fill_rect(6.0, 6.0, 18.0, 18.0)],
        Icon::Next => vec![
            fill_tri((4.0, 6.0), (10.2, 12.0), (4.0, 18.0)),
            fill_tri((11.0, 6.0), (17.2, 12.0), (11.0, 18.0)),
            fill_rect(17.8, 6.0, 20.0, 18.0),
        ],
        Icon::Shuffle => vec![
            line(&[(3.0, 17.0), (7.5, 17.0)]),
            curve((7.5, 17.0), (11.0, 17.0), (12.5, 7.0), (16.0, 7.0)),
            line(&[(16.0, 7.0), (20.0, 7.0)]),
            line(&[(17.5, 4.5), (20.0, 7.0), (17.5, 9.5)]),
            line(&[(3.0, 7.0), (7.5, 7.0)]),
            curve((7.5, 7.0), (11.0, 7.0), (12.5, 17.0), (16.0, 17.0)),
            line(&[(16.0, 17.0), (20.0, 17.0)]),
            line(&[(17.5, 14.5), (20.0, 17.0), (17.5, 19.5)]),
            dot(3.0, 17.0),
            dot(3.0, 7.0),
        ],
        Icon::Repeat | Icon::RepeatOne => {
            let mut v = vec![
                line(&[(4.0, 11.0), (4.0, 9.0)]),
                curve((4.0, 9.0), (4.0, 7.3), (5.3, 6.0), (7.0, 6.0)),
                line(&[(7.0, 6.0), (19.0, 6.0)]),
                line(&[(16.5, 3.5), (19.0, 6.0), (16.5, 8.5)]),
                line(&[(20.0, 13.0), (20.0, 15.0)]),
                curve((20.0, 15.0), (20.0, 16.7), (18.7, 18.0), (17.0, 18.0)),
                line(&[(17.0, 18.0), (5.0, 18.0)]),
                line(&[(7.5, 15.5), (5.0, 18.0), (7.5, 20.5)]),
                dot(4.0, 11.0),
                dot(20.0, 13.0),
            ];
            if icon == Icon::RepeatOne {
                v.push(Shape::line(
                    vec![g.p(11.0, 10.2), g.p(12.6, 9.2), g.p(12.6, 14.8)],
                    Stroke::new(1.6 * g.unit, color),
                ));
            }
            v
        }
    };
    painter.extend(shapes);
}

/// What sits on a classic button.
pub enum Face<'a> {
    Icon(Icon),
    Text(&'a str),
}

/// A two-state bevelled button with no animation (Android `btn_classic`):
/// raised = light top-left edge and dark bottom-right edge, pressed = the
/// other way round. `toggle` is `Some(on)` for switches (shuffle, repeat,
/// the window buttons): when on, their symbol glows green. `name` is what
/// screen readers (and Windows UI automation) call the button.
pub fn classic_button(
    ui: &mut egui::Ui,
    size: Vec2,
    face: Face<'_>,
    name: &str,
    toggle: Option<bool>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let lit = toggle.unwrap_or(false);
    resp.widget_info(|| match toggle {
        Some(on) => egui::WidgetInfo::selected(egui::Role::Button, true, on, name),
        None => egui::WidgetInfo::labeled(egui::Role::Button, true, name),
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let pressed = resp.is_pointer_button_down_on();
    let painter = ui.painter();
    let bevel = 2.0;
    let (outer, inner, face_color) = if pressed {
        (BUTTON_LIGHT, BUTTON_SHADOW, BUTTON_PRESSED)
    } else {
        (BUTTON_SHADOW, BUTTON_LIGHT, BUTTON_FACE)
    };
    painter.rect_filled(rect, CornerRadius::ZERO, outer);
    let mut top_left = rect;
    top_left.max -= vec2(bevel, bevel);
    painter.rect_filled(top_left, CornerRadius::ZERO, inner);
    let face_rect = rect.shrink(bevel);
    painter.rect_filled(face_rect, CornerRadius::ZERO, face_color);

    // Pressed: the symbol sinks by a pixel.
    let shift = if pressed { vec2(1.0, 1.0) } else { Vec2::ZERO };
    let color = if lit { TOGGLE_ON } else { ICON };
    match face {
        Face::Icon(icon) => {
            let side = face_rect.height().min(face_rect.width()) * 0.85;
            let icon_rect = Rect::from_center_size(face_rect.center() + shift, vec2(side, side));
            paint(painter, icon_rect, icon, color);
        }
        Face::Text(text) => {
            painter.text(
                face_rect.center() + shift,
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(12.0),
                color,
            );
        }
    }
    resp
}
