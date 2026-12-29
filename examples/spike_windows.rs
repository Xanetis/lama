// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Spike 1: four borderless egui windows with Winamp-style magnetic docking.
//!
//! What it checks (see NOTES.md, "Test 1"):
//! - borderless windows with a custom title bar, dragged by hand,
//! - snapping to other windows and to the screen edges,
//! - the player drags its docked group, any other window moves alone,
//! - one taskbar entry, minimize/restore of the whole group,
//! - zero repaints when idle (frame counters in every window),
//! - app-wide scale 1x..2x.
//!
//! Throwaway code: only `lama::docking` is meant to survive.

use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, pos2, vec2,
};
use lama::{docking, win32};

// --- Palette (SPEC §10) -----------------------------------------------------

const BG: Color32 = Color32::from_rgb(0x1C, 0x1D, 0x22);
const PANEL: Color32 = Color32::from_rgb(0x26, 0x27, 0x2E);
const BUTTON: Color32 = Color32::from_rgb(0x4A, 0x4B, 0x54);
const GREEN: Color32 = Color32::from_rgb(0x00, 0xE0, 0x00);
const GRIP: Color32 = Color32::from_rgb(0x00, 0x90, 0x00);
const SELECTION: Color32 = Color32::from_rgb(0x0A, 0x1E, 0x5C);

const TITLE_H: f32 = 16.0;
/// Smallest size of the resizable windows, in points.
const MIN_SIZE: Vec2 = vec2(200.0, 80.0);
const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const ROOT_TITLE: &str = "Lama (test okien)";

// --- Windows ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Win {
    Player = 0,
    Eq = 1,
    Playlist = 2,
    Library = 3,
}

const ALL: [Win; 4] = [Win::Player, Win::Eq, Win::Playlist, Win::Library];
const CHILDREN: [Win; 3] = [Win::Eq, Win::Playlist, Win::Library];

impl Win {
    fn index(self) -> usize {
        self as usize
    }

    fn id(self) -> ViewportId {
        match self {
            Win::Player => ViewportId::ROOT,
            Win::Eq => ViewportId::from_hash_of("lama-eq"),
            Win::Playlist => ViewportId::from_hash_of("lama-playlist"),
            Win::Library => ViewportId::from_hash_of("lama-library"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Win::Player => "LAMA",
            Win::Eq => "KOREKTOR",
            Win::Playlist => "PLAYLISTA",
            Win::Library => "BIBLIOTEKA",
        }
    }

    fn resizable(self) -> bool {
        matches!(self, Win::Playlist | Win::Library)
    }

    /// Default size in points at scale 1.
    fn base_size(self) -> Vec2 {
        match self {
            Win::Player => vec2(360.0, 150.0),
            Win::Eq => vec2(360.0, 120.0),
            Win::Playlist => vec2(360.0, 220.0),
            Win::Library => vec2(320.0, 490.0),
        }
    }
}

// --- Shared state -------------------------------------------------------------

struct Drag {
    owner: Win,
    moving: Vec<Win>,
    start_cursor: Pos2,
    start_pos: Vec<Pos2>,
}

/// Our own resize (instead of the native sizing loop) so edges can snap.
struct Resize {
    owner: Win,
    edges: docking::Edges,
    icon: egui::CursorIcon,
    start_cursor: Pos2,
    start_rect: Rect,
}

struct Shared {
    /// Authoritative outer rectangles in global points.
    rect: [Rect; 4],
    /// Rectangle each child window was created with (its builder must stay
    /// constant, or egui would keep patching the native window).
    spawn_rect: [Rect; 4],
    open: [bool; 4],
    /// Child windows already set up natively: owned by the player, DWM
    /// animations off, shown. Reset on close, since reopening creates a new
    /// native window.
    ready: [bool; 4],
    /// Children hidden by Windows because the player is minimized.
    hidden: bool,
    threshold: f32,
    scale: f32,
    drag: Option<Drag>,
    resize: Option<Resize>,
    /// Layout to apply (player position in points) once a new scale is in
    /// effect: sizes sent in the same frame as the zoom change would still
    /// be converted to pixels with the old scale.
    pending_layout: Option<Pos2>,
    frames: [u64; 4],
}

type SharedRef = Arc<Mutex<Shared>>;

impl Shared {
    fn new(player_pos: Pos2) -> Self {
        let mut s = Self {
            rect: [Rect::NOTHING; 4],
            spawn_rect: [Rect::NOTHING; 4],
            open: [true; 4],
            ready: [false; 4],
            hidden: false,
            threshold: 18.0,
            scale: 1.0,
            drag: None,
            resize: None,
            pending_layout: None,
            frames: [0; 4],
        };
        s.default_layout(player_pos);
        s.spawn_rect = s.rect;
        s
    }

    /// Player at `player_pos`; EQ and playlist stacked under it; library on
    /// the right, as tall as the left column.
    fn default_layout(&mut self, player_pos: Pos2) {
        let mut y = player_pos.y;
        let x = player_pos.x;
        for w in [Win::Player, Win::Eq, Win::Playlist] {
            let size = w.base_size();
            self.rect[w.index()] = Rect::from_min_size(pos2(x, y), size);
            if w == Win::Player || self.open[w.index()] {
                y += size.y;
            }
        }
        let lib_w = Win::Library.base_size().x;
        self.rect[Win::Library.index()] = Rect::from_min_size(
            pos2(x + Win::Player.base_size().x, player_pos.y),
            vec2(lib_w, y - player_pos.y),
        );
    }

    fn visible_rects(&self) -> [Option<Rect>; 4] {
        ALL.map(|w| {
            let shown = w == Win::Player || (self.open[w.index()] && !self.hidden);
            shown.then_some(self.rect[w.index()])
        })
    }
}

/// Opens or closes a child window.
fn set_open(s: &mut Shared, win: Win, open: bool) {
    let i = win.index();
    s.open[i] = open;
    s.ready[i] = false;
    if open {
        s.spawn_rect[i] = s.rect[i];
    }
}

/// Sends position and size of every window to the native windows.
fn push_layout(ctx: &egui::Context, s: &Shared) {
    for w in ALL {
        if w == Win::Player || s.open[w.index()] {
            let r = s.rect[w.index()];
            ctx.send_viewport_cmd_to(w.id(), ViewportCommand::OuterPosition(r.min));
            ctx.send_viewport_cmd_to(w.id(), ViewportCommand::InnerSize(r.size()));
        }
    }
}

// --- Common window chrome ------------------------------------------------------

/// Cursor position in global points, straight from the OS. (Adding the
/// in-window pointer position to egui's window position lags behind: the
/// two come from different moments while the window is moving.)
fn global_cursor(ui: &egui::Ui) -> Option<Pos2> {
    let (x, y) = win32::cursor_pos()?;
    Some(pos2(x as f32, y as f32) / ui.ctx().pixels_per_point())
}

/// Work area (without the taskbar) of the monitor under the cursor, in points.
fn screen_rect(ui: &egui::Ui) -> Option<Rect> {
    let (x, y) = win32::cursor_pos()?;
    let (l, t, r, b) = win32::work_area_at(x, y)?;
    let ppp = ui.ctx().pixels_per_point();
    Some(Rect::from_min_max(
        pos2(l as f32, t as f32) / ppp,
        pos2(r as f32, b as f32) / ppp,
    ))
}

fn native_title(win: Win) -> String {
    match win {
        Win::Player => ROOT_TITLE.to_owned(),
        _ => format!("Lama — {}", win.title()),
    }
}

/// Native setup of child windows that egui has created since the last
/// pass: owner = player (Windows then raises, hides and restores the group
/// together, Alt+Tab included), no DWM animations, then shown. Children are
/// created hidden so the opening animation never plays. Returns whether
/// some open window does not exist yet.
fn setup_children(ctx: &egui::Context, s: &mut Shared) -> bool {
    let mut waiting = false;
    for w in CHILDREN {
        let i = w.index();
        if !s.open[i] || s.ready[i] {
            continue;
        }
        let (Some(child), Some(root)) = (
            win32::find_thread_window(&native_title(w)),
            win32::find_thread_window(ROOT_TITLE),
        ) else {
            waiting = true;
            continue;
        };
        win32::set_owner(child, root);
        win32::disable_transitions(child);
        ctx.send_viewport_cmd_to(w.id(), ViewportCommand::Visible(true));
        s.ready[i] = win32::owner_of(child) == Some(root);
        waiting |= !s.ready[i];
    }
    waiting
}

/// Draws the custom title bar and handles dragging. Returns which title-bar
/// buttons were clicked: (minimize, close).
fn title_bar(ui: &mut egui::Ui, shared: &SharedRef, win: Win) -> (bool, bool) {
    let full = ui.max_rect();
    let bar = Rect::from_min_size(full.min, vec2(full.width(), TITLE_H));
    let resp = ui.interact(bar, ui.scope_id().with("title"), Sense::click_and_drag());

    let painter = ui.painter();
    painter.rect_filled(bar, CornerRadius::ZERO, PANEL);
    painter.text(
        bar.left_center() + vec2(6.0, 0.0),
        Align2::LEFT_CENTER,
        win.title(),
        FontId::proportional(11.0),
        GREEN,
    );

    let mut minimize = false;
    let mut close = false;
    let btn = vec2(TITLE_H - 4.0, TITLE_H - 4.0);
    let close_rect = Rect::from_center_size(bar.right_center() - vec2(TITLE_H / 2.0, 0.0), btn);
    if small_button(ui, close_rect, "x", "close") {
        close = true;
    }
    if win == Win::Player {
        let min_rect = close_rect.translate(vec2(-TITLE_H, 0.0));
        if small_button(ui, min_rect, "_", "min") {
            minimize = true;
        }
    }

    handle_drag(ui, shared, win, &resp);
    (minimize, close)
}

fn small_button(ui: &mut egui::Ui, rect: Rect, label: &str, salt: &str) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with(salt), Sense::click());
    let fill = if resp.hovered() { GREEN } else { BUTTON };
    ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::monospace(10.0),
        BG,
    );
    resp.clicked()
}

fn handle_drag(ui: &egui::Ui, shared: &SharedRef, win: Win, resp: &egui::Response) {
    let mut s = shared.lock().unwrap();

    if resp.drag_started()
        && let Some(now) = global_cursor(ui)
    {
        // egui reports the drag start only after the pointer has already
        // moved past its drag threshold; anchor at the press, not here.
        // (The window has not moved yet, so local positions still match.)
        let since_press = ui.input(
            |i| match (i.pointer.latest_pos(), i.pointer.press_origin()) {
                (Some(latest), Some(origin)) => latest - origin,
                _ => Vec2::ZERO,
            },
        );
        let cursor = now - since_press;
        let moving: Vec<Win> = if win == Win::Player {
            docking::docked_group(&s.visible_rects(), Win::Player.index())
                .into_iter()
                .map(|i| ALL[i])
                .collect()
        } else {
            vec![win]
        };
        let start_pos = moving.iter().map(|w| s.rect[w.index()].min).collect();
        s.drag = Some(Drag {
            owner: win,
            moving,
            start_cursor: cursor,
            start_pos,
        });
    }

    // Also on release: the last move often arrives in the same frame as it.
    if (resp.dragged() || resp.drag_stopped())
        && let Some(cursor) = global_cursor(ui)
        && let Some(drag) = s.drag.as_ref().filter(|d| d.owner == win)
    {
        let delta = cursor - drag.start_cursor;
        let moved: Vec<Rect> = drag
            .moving
            .iter()
            .zip(&drag.start_pos)
            .map(|(w, p)| Rect::from_min_size(*p + delta, s.rect[w.index()].size()))
            .collect();
        let visible = s.visible_rects();
        let others: Vec<Rect> = ALL
            .iter()
            .filter(|w| !drag.moving.contains(w))
            .filter_map(|w| visible[w.index()])
            .collect();
        let snap = docking::snap_group_offset(&moved, &others, screen_rect(ui), s.threshold);

        let updates: Vec<(Win, Rect)> = drag
            .moving
            .iter()
            .zip(moved)
            .map(|(w, r)| (*w, r.translate(snap)))
            .collect();
        for (w, r) in updates {
            if s.rect[w.index()].min != r.min {
                s.rect[w.index()] = r;
                ui.ctx()
                    .send_viewport_cmd_to(w.id(), ViewportCommand::OuterPosition(r.min));
            }
        }
    }

    if resp.drag_stopped() && s.drag.as_ref().is_some_and(|d| d.owner == win) {
        s.drag = None;
    }
}

/// Resizing by the left, right and bottom edges and the bottom corners,
/// with a visible grip in the bottom-right one. Moving edges stick to the
/// edges of other windows and of the screen. Call it last, so the edges sit
/// above the content.
fn resize_edges(ui: &mut egui::Ui, shared: &SharedRef, win: Win) {
    use egui::CursorIcon as C;
    const EDGE: f32 = 5.0;
    const CORNER: f32 = 16.0;
    let e = |left, right, bottom| docking::Edges {
        left,
        right,
        top: false,
        bottom,
    };

    let f = ui.max_rect();
    let top = f.top() + TITLE_H;
    let zones = [
        (
            Rect::from_min_max(f.max - vec2(CORNER, CORNER), f.max),
            e(false, true, true),
            C::ResizeNwSe,
        ),
        (
            Rect::from_min_max(
                pos2(f.left(), f.bottom() - CORNER),
                pos2(f.left() + CORNER, f.bottom()),
            ),
            e(true, false, true),
            C::ResizeNeSw,
        ),
        (
            Rect::from_min_max(
                pos2(f.right() - EDGE, top),
                pos2(f.right(), f.bottom() - CORNER),
            ),
            e(false, true, false),
            C::ResizeHorizontal,
        ),
        (
            Rect::from_min_max(
                pos2(f.left(), top),
                pos2(f.left() + EDGE, f.bottom() - CORNER),
            ),
            e(true, false, false),
            C::ResizeHorizontal,
        ),
        (
            Rect::from_min_max(
                pos2(f.left() + CORNER, f.bottom() - EDGE),
                pos2(f.right() - CORNER, f.bottom()),
            ),
            e(false, false, true),
            C::ResizeVertical,
        ),
    ];

    let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
    let mut s = shared.lock().unwrap();

    // Start on the press itself, not after egui's drag threshold, so the
    // edge does not lag behind the cursor.
    if s.resize.is_none() && s.drag.is_none() {
        for (k, (rect, edges, icon)) in zones.into_iter().enumerate() {
            let resp = ui.interact(rect, ui.scope_id().with(("resize", k)), Sense::drag());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(icon);
                if pressed && let Some(cursor) = global_cursor(ui) {
                    s.resize = Some(Resize {
                        owner: win,
                        edges,
                        icon,
                        start_cursor: cursor,
                        start_rect: s.rect[win.index()],
                    });
                }
            }
        }
    }

    if let Some(r) = s.resize.as_ref().filter(|r| r.owner == win)
        && let Some(cursor) = global_cursor(ui)
    {
        ui.ctx().set_cursor_icon(r.icon);
        let d = cursor - r.start_cursor;
        let mut raw = r.start_rect;
        if r.edges.left {
            raw.min.x += d.x;
        }
        if r.edges.right {
            raw.max.x += d.x;
        }
        if r.edges.bottom {
            raw.max.y += d.y;
        }
        let visible = s.visible_rects();
        let others: Vec<Rect> = ALL
            .iter()
            .filter(|w| **w != win)
            .filter_map(|w| visible[w.index()])
            .collect();
        let new = docking::snap_resize(
            raw,
            r.edges,
            MIN_SIZE,
            &others,
            screen_rect(ui),
            s.threshold,
        );
        let old = s.rect[win.index()];
        if new != old {
            s.rect[win.index()] = new;
            if new.min != old.min {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::OuterPosition(new.min));
            }
            if new.size() != old.size() {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::InnerSize(new.size()));
            }
        }
        if !down {
            s.resize = None;
        }
    }
    drop(s);

    // Grip: four diagonal strokes in the bottom-right corner.
    let painter = ui.painter();
    for k in 0..4 {
        let o = 3.0 + 3.5 * k as f32;
        painter.line_segment(
            [
                pos2(f.max.x - o, f.max.y - 2.0),
                pos2(f.max.x - 2.0, f.max.y - o),
            ],
            Stroke::new(1.5, GRIP),
        );
    }
}

/// Everything every window does each frame before its own content.
/// Returns the content rectangle below the title bar.
fn window_frame(ui: &mut egui::Ui, shared: &SharedRef, win: Win) -> (Rect, bool, bool) {
    {
        let mut s = shared.lock().unwrap();
        s.frames[win.index()] += 1;
        // Accept the OS-reported rectangle (e.g. after a native resize),
        // but never while we are dragging windows ourselves.
        if s.drag.is_none()
            && s.resize.is_none()
            && let Some(outer) = ui.input(|i| i.viewport().outer_rect)
        {
            s.rect[win.index()] = outer;
        }
    }
    ui.painter()
        .rect_filled(ui.max_rect(), CornerRadius::ZERO, BG);
    let (minimize, close) = title_bar(ui, shared, win);
    let mut content = ui.max_rect();
    content.min.y += TITLE_H;
    (content.shrink(6.0), minimize, close)
}

fn frame_counter(ui: &mut egui::Ui, shared: &SharedRef, win: Win) {
    let n = shared.lock().unwrap().frames[win.index()];
    ui.label(
        egui::RichText::new(format!("klatki: {n}"))
            .color(BUTTON)
            .small(),
    );
}

// --- Window contents ----------------------------------------------------------

fn player_content(ui: &mut egui::Ui, shared: &SharedRef) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("01. Test okien — przewijany tytuł").color(GREEN));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new("3:12").color(GREEN).monospace());
        });
    });

    // Static fake visualizer: green -> yellow -> red towards the top.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
    let bars = 28;
    let w = rect.width() / bars as f32;
    for i in 0..bars {
        let level = ((i as f32 * 0.7).sin() * 0.5 + 0.5) * 0.9 + 0.1;
        let segments = (level * 8.0) as usize;
        for seg in 0..segments {
            let t = seg as f32 / 7.0;
            let color = if t < 0.55 {
                GREEN
            } else if t < 0.85 {
                Color32::YELLOW
            } else {
                Color32::RED
            };
            let y0 = rect.bottom() - (seg as f32 + 1.0) * (rect.height() / 8.0);
            let r = Rect::from_min_size(
                pos2(rect.left() + i as f32 * w + 1.0, y0 + 1.0),
                vec2(w - 2.0, rect.height() / 8.0 - 1.0),
            );
            painter.rect_filled(r, CornerRadius::ZERO, color);
        }
    }

    // Fake progress bar.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(2), PANEL);
    let mut done = rect;
    done.set_width(rect.width() * 0.4);
    ui.painter()
        .rect_filled(done, CornerRadius::same(2), SELECTION);

    let mut s = shared.lock().unwrap();
    ui.horizontal(|ui| {
        for label in ["|<", ">", "||", "[]", ">|"] {
            let _ = ui.add(
                egui::Button::new(label)
                    .fill(BUTTON)
                    .min_size(vec2(28.0, 18.0)),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for w in [Win::Library, Win::Playlist, Win::Eq] {
                let label = match w {
                    Win::Eq => "EQ",
                    Win::Playlist => "PL",
                    _ => "BIB",
                };
                let i = w.index();
                if ui.add(egui::Button::selectable(s.open[i], label)).clicked() {
                    let open = !s.open[i];
                    set_open(&mut s, w, open);
                }
            }
        });
    });
    drop(s);
    frame_counter(ui, shared, Win::Player);
}

fn eq_content(ui: &mut egui::Ui, shared: &SharedRef) {
    // Vertical slider length comes from `slider_width`.
    ui.spacing_mut().slider_width = 60.0;
    ui.horizontal(|ui| {
        let mut v = 0.0_f32;
        for label in [
            "pre", "60", "170", "310", "600", "1k", "3k", "6k", "12k", "14k", "16k",
        ] {
            ui.vertical(|ui| {
                ui.add(
                    egui::Slider::new(&mut v, -12.0..=12.0)
                        .vertical()
                        .show_value(false),
                );
                ui.label(egui::RichText::new(label).small().color(GREEN));
            });
        }
    });
    frame_counter(ui, shared, Win::Eq);
}

fn playlist_content(ui: &mut egui::Ui, shared: &SharedRef) {
    frame_counter(ui, shared, Win::Playlist);
    let row_h = 16.0;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, row_h, 200, |ui, range| {
            for i in range {
                let color = if i == 1 { Color32::WHITE } else { GREEN };
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{:02}. Utwór testowy {i}", i + 1))
                            .color(color),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new("3:25").color(GREEN).monospace());
                    });
                });
            }
        });
}

fn library_content(ui: &mut egui::Ui, shared: &SharedRef) {
    let ctx = ui.ctx().clone();
    let mut s = shared.lock().unwrap();

    ui.label(egui::RichText::new("Ustawienia testu").color(Color32::WHITE));
    ui.add(egui::Slider::new(&mut s.threshold, 5.0..=30.0).text("próg przyklejania [pt]"));

    let mut scale = s.scale;
    egui::ComboBox::from_label("skala")
        .selected_text(format!("{scale}×"))
        .show_ui(ui, |ui| {
            for v in SCALES {
                ui.selectable_value(&mut scale, v, format!("{v}×"));
            }
        });
    if scale != s.scale {
        // Points get bigger: convert the player's position to the new
        // points so it stays put physically, then lay everything out again.
        let player = s.rect[Win::Player.index()].min;
        let anchor = (player.to_vec2() * (s.scale / scale)).to_pos2();
        s.scale = scale;
        ctx.set_zoom_factor(scale);
        s.pending_layout = Some(anchor);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    if ui.button("Przywróć domyślne ułożenie").clicked() {
        let anchor = s.rect[Win::Player.index()].min;
        s.default_layout(anchor);
        push_layout(&ctx, &s);
    }

    ui.separator();
    let group = docking::docked_group(&s.visible_rects(), Win::Player.index());
    ui.label(
        egui::RichText::new(format!(
            "grupa odtwarzacza: {:?}",
            group.iter().map(|&i| ALL[i]).collect::<Vec<_>>()
        ))
        .small()
        .color(GREEN),
    );
    for w in ALL {
        let r = s.rect[w.index()];
        ui.label(
            egui::RichText::new(format!(
                "{:?}: ({:.0}, {:.0}) {:.0}×{:.0}",
                w,
                r.min.x,
                r.min.y,
                r.width(),
                r.height()
            ))
            .small()
            .monospace()
            .color(GREEN),
        );
    }
    drop(s);
    ui.separator();
    frame_counter(ui, shared, Win::Library);
}

// --- Child windows --------------------------------------------------------------

fn child_ui(ui: &mut egui::Ui, shared: &SharedRef, win: Win) {
    if ui.input(|i| i.viewport().close_requested()) {
        // Alt+F4 on a child closes only that window.
        close_child(ui.ctx(), shared, win);
        return;
    }
    let (content, _, close) = window_frame(ui, shared, win);
    if close {
        close_child(ui.ctx(), shared, win);
    }
    let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content));
    match win {
        Win::Eq => eq_content(&mut content_ui, shared),
        Win::Playlist => playlist_content(&mut content_ui, shared),
        Win::Library => library_content(&mut content_ui, shared),
        Win::Player => unreachable!(),
    }
    if win.resizable() {
        resize_edges(ui, shared, win);
    }
}

fn close_child(ctx: &egui::Context, shared: &SharedRef, win: Win) {
    set_open(&mut shared.lock().unwrap(), win, false);
    ctx.request_repaint_of(ViewportId::ROOT);
}

// --- App ----------------------------------------------------------------------

struct SpikeApp {
    shared: SharedRef,
}

impl eframe::App for SpikeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Windows hides and restores the owned child windows by itself;
        // we only track it so hidden windows are left out of docking.
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.shared.lock().unwrap().hidden = minimized;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let (content, minimize, close) = window_frame(ui, &self.shared, Win::Player);
        if close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if minimize {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        {
            let mut s = self.shared.lock().unwrap();
            if let Some(anchor) = s.pending_layout {
                let native = ctx.native_pixels_per_point().unwrap_or(1.0);
                if (ctx.pixels_per_point() - native * s.scale).abs() < 1e-3 {
                    s.pending_layout = None;
                    s.default_layout(anchor);
                    push_layout(&ctx, &s);
                } else {
                    ctx.request_repaint();
                }
            }
        }
        let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content));
        player_content(&mut content_ui, &self.shared);

        // Child windows must be declared on every pass of the player.
        let mut s = self.shared.lock().unwrap();
        for w in CHILDREN {
            if !s.open[w.index()] {
                continue;
            }
            let r = s.spawn_rect[w.index()];
            let builder = ViewportBuilder::default()
                .with_title(native_title(w))
                .with_decorations(false)
                .with_taskbar(false)
                .with_resizable(w.resizable())
                .with_min_inner_size(MIN_SIZE)
                .with_visible(false)
                .with_position(r.min)
                .with_inner_size(r.size());
            let shared = self.shared.clone();
            ctx.show_viewport_deferred(w.id(), builder, move |ui, _class| {
                child_ui(ui, &shared, w);
            });
        }
        // Native windows appear after this pass; keep checking until they do.
        if setup_children(&ctx, &mut s) {
            ctx.request_repaint();
        }
    }
}

fn main() -> eframe::Result {
    let player_pos = pos2(200.0, 150.0);
    let shared: SharedRef = Arc::new(Mutex::new(Shared::new(player_pos)));

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(ROOT_TITLE)
            .with_decorations(false)
            .with_resizable(false)
            .with_position(player_pos)
            .with_inner_size(Win::Player.base_size()),
        ..Default::default()
    };

    eframe::run_native(
        ROOT_TITLE,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            Ok(Box::new(SpikeApp { shared }))
        }),
    )
}
