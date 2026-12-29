// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The four Winamp-style windows (SPEC section 10): borderless, with our own
//! title bar, magnetic docking, group moves, own resizing with snapping,
//! the player as owner of the others (raise, minimize, Alt+Tab together),
//! no DWM animations, app-wide scale. Proven in `examples/spike_windows.rs`.

use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align2, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, pos2, vec2,
};

use super::theme::{BG, BUTTON, CURRENT, ERROR, GREEN, GRIP, PANEL};
use crate::persist::SavedLayout;
use crate::{docking, lang, win32};

pub const TITLE_H: f32 = 16.0;
/// Smallest size of the resizable windows, in points.
pub const MIN_SIZE: Vec2 = vec2(200.0, 80.0);
pub const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
/// Windows closer than this snap to each other, in points.
pub const DEFAULT_SNAP: f32 = 18.0;
/// Native title of the player window: also the taskbar entry. Child windows
/// are found by their titles, so all four must stay unique.
pub const ROOT_TITLE: &str = if DEV { "Lama DEV" } else { "Lama" };
/// Development build: has its own data folder, and says so in its title.
const DEV: bool = cfg!(debug_assertions);

// --- Windows ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Win {
    Player = 0,
    Eq = 1,
    Playlist = 2,
    Library = 3,
}

pub const ALL: [Win; 4] = [Win::Player, Win::Eq, Win::Playlist, Win::Library];
pub const CHILDREN: [Win; 3] = [Win::Eq, Win::Playlist, Win::Library];

impl Win {
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn id(self) -> ViewportId {
        match self {
            Win::Player => ViewportId::ROOT,
            Win::Eq => ViewportId::from_hash_of("lama-eq"),
            Win::Playlist => ViewportId::from_hash_of("lama-playlist"),
            Win::Library => ViewportId::from_hash_of("lama-library"),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Win::Player => "LAMA",
            Win::Eq => lang::t().win_eq,
            Win::Playlist => lang::t().win_playlist,
            Win::Library => lang::t().win_library,
        }
    }

    pub fn resizable(self) -> bool {
        matches!(self, Win::Playlist | Win::Library)
    }

    /// Default size in points at scale 1.
    pub fn base_size(self) -> Vec2 {
        match self {
            // 15 % taller than first planned, for a taller visualizer (decision 30).
            Win::Player => vec2(360.0, 172.0),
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

pub struct Layout {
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
    /// Rectangles to apply once a new scale is in effect: sizes sent in the
    /// same frame as the zoom change would still be converted to pixels with
    /// the old scale.
    pending_layout: Option<[Rect; 4]>,
    /// Restored at start-up: send the saved rectangles once the saved scale
    /// is in effect, and check they are still on a screen.
    pending_restore: bool,
}

pub type LayoutRef = Arc<Mutex<Layout>>;

impl Layout {
    pub fn new(player_pos: Pos2) -> Self {
        let mut s = Self {
            rect: [Rect::NOTHING; 4],
            spawn_rect: [Rect::NOTHING; 4],
            open: [true; 4],
            ready: [false; 4],
            hidden: false,
            threshold: DEFAULT_SNAP,
            scale: 1.0,
            drag: None,
            resize: None,
            pending_layout: None,
            pending_restore: false,
        };
        s.default_layout(player_pos);
        s.spawn_rect = s.rect;
        s
    }

    /// Player at `player_pos`; EQ and playlist stacked under it; library on
    /// the right, as tall as the left column.
    pub fn default_layout(&mut self, player_pos: Pos2) {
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

    pub fn to_saved(&self) -> SavedLayout {
        SavedLayout {
            rects: self.rect.map(|r| [r.min.x, r.min.y, r.width(), r.height()]),
            open: self.open,
            scale: self.scale,
            snap_threshold: self.threshold,
        }
    }

    /// The saved arrangement; anything implausible falls back to defaults.
    pub fn from_saved(saved: &SavedLayout) -> Self {
        let mut l = Self::new(pos2(200.0, 150.0));
        if saved
            .rects
            .iter()
            .all(|r| r[2] >= 50.0 && r[3] >= 50.0 && r.iter().all(|v| v.is_finite()))
        {
            l.rect = saved
                .rects
                .map(|r| Rect::from_min_size(pos2(r[0], r[1]), vec2(r[2], r[3])));
            // The player grew after this layout was saved (decision 30):
            // push what sat below it down by as much, and stretch a window
            // docked beside it, so nothing overlaps.
            let player = l.rect[Win::Player.index()];
            let grow = Win::Player.base_size().y - player.height();
            if grow.abs() > 0.5 {
                let old_bottom = player.bottom();
                for w in [Win::Eq, Win::Playlist, Win::Library] {
                    let r = &mut l.rect[w.index()];
                    if r.top() >= old_bottom - docking::TOUCH_EPS {
                        *r = r.translate(vec2(0.0, grow));
                    } else if (r.top() - player.top()).abs() <= docking::TOUCH_EPS
                        && r.bottom() >= old_bottom - docking::TOUCH_EPS
                    {
                        r.max.y += grow;
                    }
                }
            }
            // Fixed-size windows keep their designed size.
            for w in [Win::Player, Win::Eq] {
                let i = w.index();
                l.rect[i] = Rect::from_min_size(l.rect[i].min, w.base_size());
            }
        }
        l.open = saved.open;
        l.open[Win::Player.index()] = true;
        if SCALES.contains(&saved.scale) {
            l.scale = saved.scale;
        }
        l.set_threshold(saved.snap_threshold);
        l.spawn_rect = l.rect;
        l.pending_restore = true;
        l
    }

    pub fn is_open(&self, win: Win) -> bool {
        win == Win::Player || self.open[win.index()]
    }

    pub fn player_pos(&self) -> Pos2 {
        self.rect[Win::Player.index()].min
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// How close windows snap to each other; 0: they do not.
    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    pub fn set_threshold(&mut self, points: f32) {
        self.threshold = if points > 0.0 {
            points.clamp(5.0, 30.0)
        } else {
            0.0
        };
    }

    /// Where the windows go when the scale changes to `scale`, in the new
    /// points. The player stays put; the windows docked to it keep their
    /// place beside it, the others the place on the screen. Sizes in points
    /// stay the same, so everything grows or shrinks alike.
    fn rescaled(&self, scale: f32) -> [Rect; 4] {
        let from = self.pending_layout.unwrap_or(self.rect);
        let ratio = self.scale / scale;
        let player = from[Win::Player.index()].min;
        let docked = docking::docked_group(&self.shown(&from), Win::Player.index());
        ALL.map(|w| {
            let r = from[w.index()];
            let min = if docked.contains(&w.index()) || !self.is_open(w) {
                player.to_vec2() * ratio + (r.min - player)
            } else {
                r.min.to_vec2() * ratio
            };
            Rect::from_min_size(min.to_pos2(), r.size())
        })
    }

    /// Moves the player and what is docked to it into `screen`, if it sticks
    /// out and fits; if it does not fit, then at least the player.
    fn fit(&mut self, screen: Rect) {
        let docked = docking::docked_group(&self.shown(&self.rect), Win::Player.index());
        let player = self.rect[Win::Player.index()];
        let all = docked
            .iter()
            .fold(player, |all, &i| all.union(self.rect[i]));
        let shift = |all: egui::Rangef, player: egui::Rangef, screen: egui::Rangef| {
            let r = if all.span() <= screen.span() {
                all
            } else {
                player
            };
            // The top left corner matters most.
            (screen.max - r.max).min(0.0).max(screen.min - r.min)
        };
        let shift = vec2(
            shift(all.x_range(), player.x_range(), screen.x_range()),
            shift(all.y_range(), player.y_range(), screen.y_range()),
        );
        for w in ALL {
            if docked.contains(&w.index()) || !self.is_open(w) {
                let r = &mut self.rect[w.index()];
                *r = r.translate(shift);
            }
        }
    }

    fn shown(&self, rects: &[Rect; 4]) -> [Option<Rect>; 4] {
        ALL.map(|w| self.is_open(w).then_some(rects[w.index()]))
    }

    /// Outer rectangle of a window in global points.
    pub fn rect(&self, win: Win) -> Rect {
        self.rect[win.index()]
    }

    fn visible_rects(&self) -> [Option<Rect>; 4] {
        ALL.map(|w| {
            let shown = w == Win::Player || (self.open[w.index()] && !self.hidden);
            shown.then_some(self.rect[w.index()])
        })
    }
}

/// Opens or closes a child window.
pub fn set_open(s: &mut Layout, win: Win, open: bool) {
    let i = win.index();
    s.open[i] = open;
    s.ready[i] = false;
    if open {
        s.spawn_rect[i] = s.rect[i];
    }
}

/// Sends position and size of every window to the native windows.
pub fn push_layout(ctx: &egui::Context, s: &Layout) {
    for w in ALL {
        if w == Win::Player || s.open[w.index()] {
            let r = s.rect[w.index()];
            if w != Win::Player {
                // Windows still has it in pixels of the scale at creation.
                ctx.send_viewport_cmd_to(w.id(), ViewportCommand::MinInnerSize(MIN_SIZE));
            }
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

/// The cursor in global points, also outside the window (drag and drop
/// between windows).
pub fn cursor_points(ctx: &egui::Context) -> Option<Pos2> {
    let (x, y) = win32::cursor_pos()?;
    Some(pos2(x as f32, y as f32) / ctx.pixels_per_point())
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

/// Not translated: windows are found by it, and only screen readers see it.
fn native_title(win: Win) -> &'static str {
    match win {
        Win::Player => ROOT_TITLE,
        Win::Eq => "Lama — EQ",
        Win::Playlist => "Lama — PLAYLIST",
        Win::Library => "Lama — LIBRARY",
    }
}

/// Native setup of child windows that egui has created since the last
/// pass: owner = player (Windows then raises, hides and restores the group
/// together, Alt+Tab included), no DWM animations, then shown. Children are
/// created hidden so the opening animation never plays. Returns whether
/// some open window does not exist yet; `on_new` is told about each new one.
pub fn setup_children(
    ctx: &egui::Context,
    s: &mut Layout,
    on_new: impl Fn(Win, win32::WindowHandle),
) -> bool {
    let mut waiting = false;
    for w in CHILDREN {
        let i = w.index();
        if !s.open[i] || s.ready[i] {
            continue;
        }
        let (Some(child), Some(root)) = (
            win32::find_thread_window(native_title(w)),
            win32::find_thread_window(ROOT_TITLE),
        ) else {
            waiting = true;
            continue;
        };
        win32::set_owner(child, root);
        win32::disable_transitions(child);
        win32::paint_first(root, child);
        ctx.send_viewport_cmd_to(w.id(), ViewportCommand::Visible(true));
        s.ready[i] = win32::owner_of(child) == Some(root);
        waiting |= !s.ready[i];
        if s.ready[i] {
            on_new(w, child);
        }
    }
    waiting
}

/// What a window's frame leaves to the window.
pub struct Frame {
    /// The place for the content, below the title bar.
    pub content: Rect,
    pub minimize: bool,
    pub close: bool,
    pub title: egui::Response,
    /// The settings button (player only).
    pub menu: Option<egui::Response>,
}

/// Draws the custom title bar and handles dragging.
fn title_bar(ui: &mut egui::Ui, shared: &LayoutRef, win: Win) -> Frame {
    let full = ui.max_rect();
    let bar = Rect::from_min_size(full.min, vec2(full.width(), TITLE_H));
    let resp = ui.interact(bar, ui.scope_id().with("title"), Sense::click_and_drag());

    let painter = ui.painter();
    painter.rect_filled(bar, CornerRadius::ZERO, PANEL);
    let title = painter.text(
        bar.left_center() + vec2(6.0, 0.0),
        Align2::LEFT_CENTER,
        win.title(),
        FontId::proportional(11.0),
        GREEN,
    );
    if DEV && win == Win::Player {
        let badge = Rect::from_center_size(
            pos2(title.right() + 20.0, bar.center().y),
            vec2(28.0, TITLE_H - 4.0),
        );
        painter.rect_filled(badge, CornerRadius::same(2), ERROR);
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            "DEV",
            FontId::proportional(10.0),
            CURRENT,
        );
    }

    let mut minimize = false;
    let mut close = false;
    let mut menu = None;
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
        menu = Some(menu_button(ui, min_rect.translate(vec2(-TITLE_H, 0.0))));
    }

    handle_drag(ui, shared, win, &resp);
    let mut content = full;
    content.min.y += TITLE_H;
    Frame {
        content: content.shrink(6.0),
        minimize,
        close,
        title: resp,
        menu,
    }
}

/// Three lines, as menus are marked everywhere (Arimo has no such sign).
fn menu_button(ui: &mut egui::Ui, rect: Rect) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with("menu"), Sense::click());
    let name = lang::t().menu;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let fill = if resp.hovered() { GREEN } else { BUTTON };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), fill);
    for k in -1..=1 {
        let line =
            Rect::from_center_size(rect.center() + vec2(0.0, 2.5 * k as f32), vec2(7.0, 1.0));
        painter.rect_filled(line, CornerRadius::ZERO, BG);
    }
    resp.on_hover_text(name)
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

fn handle_drag(ui: &egui::Ui, shared: &LayoutRef, win: Win, resp: &egui::Response) {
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
pub fn resize_edges(ui: &mut egui::Ui, shared: &LayoutRef, win: Win) {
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
pub fn window_frame(ui: &mut egui::Ui, shared: &LayoutRef, win: Win) -> Frame {
    {
        let mut s = shared.lock().unwrap();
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
    title_bar(ui, shared, win)
}

pub fn close_child(ctx: &egui::Context, shared: &LayoutRef, win: Win) {
    set_open(&mut shared.lock().unwrap(), win, false);
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Builder for a child window. Its position and size must not change after
/// creation (egui would keep patching the native window), hence `spawn_rect`.
/// Created hidden: `setup_children` shows it once it has its owner and the
/// DWM animations are off.
pub fn child_builder(s: &Layout, win: Win) -> ViewportBuilder {
    let r = s.spawn_rect[win.index()];
    ViewportBuilder::default()
        .with_title(native_title(win))
        .with_decorations(false)
        .with_taskbar(false)
        .with_resizable(win.resizable())
        .with_min_inner_size(MIN_SIZE)
        .with_visible(false)
        .with_position(r.min)
        .with_inner_size(r.size())
}

/// The program icon for the taskbar and Alt+Tab (the exe's own icon
/// resource does not reach the window). 64 x 64 RGBA, made from
/// `assets/icon/lama_1024.png`.
pub fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../../assets/icon/lama_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

pub fn root_builder(s: &Layout) -> ViewportBuilder {
    let r = s.rect[Win::Player.index()];
    ViewportBuilder::default()
        .with_title(ROOT_TITLE)
        .with_icon(window_icon())
        .with_decorations(false)
        .with_resizable(false)
        .with_position(r.min)
        .with_inner_size(r.size())
}

/// Changes the app-wide scale. Positions and sizes are sent once the new
/// zoom is in effect (see `apply_pending_layout`).
pub fn set_scale(ctx: &egui::Context, s: &mut Layout, scale: f32) {
    if scale == s.scale {
        return;
    }
    s.pending_layout = Some(s.rescaled(scale));
    s.scale = scale;
    ctx.set_zoom_factor(scale);
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Call once, before the first pass: puts the saved scale into effect.
pub fn init(ctx: &egui::Context, s: &Layout) {
    if s.scale != 1.0 {
        ctx.set_zoom_factor(s.scale);
    }
}

/// Call on every pass of the player window.
pub fn apply_pending_layout(ctx: &egui::Context, s: &mut Layout) {
    let native = ctx.native_pixels_per_point().unwrap_or(1.0);
    let scale_in_effect = (ctx.pixels_per_point() - native * s.scale).abs() < 1e-3;
    if s.pending_restore {
        if !scale_in_effect {
            ctx.request_repaint();
            return;
        }
        s.pending_restore = false;
        // Saved on a monitor that is gone (or a different arrangement):
        // start over next to the top-left corner of the nearest screen.
        let player = s.rect[Win::Player.index()];
        if let Some(screen) = screen_of(ctx, player) {
            let visible = player.intersect(screen);
            if !visible.is_positive() || visible.width() < 60.0 || visible.height() < 16.0 {
                s.default_layout(screen.min + vec2(100.0, 100.0));
            }
        }
        push_layout(ctx, s);
        return;
    }
    if let Some(rects) = s.pending_layout {
        if scale_in_effect {
            s.pending_layout = None;
            s.rect = rects;
            fit_and_push(ctx, s);
        } else {
            ctx.request_repaint();
        }
    }
}

/// Back to the default arrangement around the player.
pub fn reset_layout(ctx: &egui::Context, s: &mut Layout) {
    let anchor = s.player_pos();
    s.default_layout(anchor);
    fit_and_push(ctx, s);
}

fn fit_and_push(ctx: &egui::Context, s: &mut Layout) {
    if let Some(screen) = screen_of(ctx, s.rect[Win::Player.index()]) {
        s.fit(screen);
    }
    // A loose window whose title bar is out of reach comes back.
    for w in CHILDREN {
        let r = s.rect[w.index()];
        let title = Rect::from_min_size(r.min, vec2(r.width(), TITLE_H));
        if let Some(screen) = screen_of(ctx, title) {
            let seen = title.intersect(screen);
            if !seen.is_positive() || seen.width() < 60.0 || seen.height() < TITLE_H / 2.0 {
                let max = (screen.max - r.size()).max(screen.min);
                s.rect[w.index()] = Rect::from_min_size(r.min.clamp(screen.min, max), r.size());
            }
        }
    }
    push_layout(ctx, s);
}

/// Work area of the monitor nearest to the middle of `r`, in points.
fn screen_of(ctx: &egui::Context, r: Rect) -> Option<Rect> {
    let ppp = ctx.pixels_per_point();
    let c = r.center() * ppp;
    let (l, t, r, b) = win32::work_area_at(c.x as i32, c.y as i32)?;
    Some(Rect::from_min_max(
        pos2(l as f32, t as f32) / ppp,
        pos2(r as f32, b as f32) / ppp,
    ))
}

/// Windows hides and restores the owned child windows by itself; this only
/// keeps hidden windows out of docking. Call from `App::logic`.
pub fn track_minimized(ctx: &egui::Context, s: &mut Layout) {
    s.hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
}

/// Ctrl and Shift for selection clicks in lists: as egui saw them, or as
/// the keyboard is right now (see `win32::ctrl_shift`).
pub fn ctrl_shift(ui: &egui::Ui) -> (bool, bool) {
    let m = ui.input(|i| i.modifiers);
    #[cfg(windows)]
    {
        let (ctrl, shift) = win32::ctrl_shift();
        (m.command || ctrl, m.shift || shift)
    }
    #[cfg(not(windows))]
    {
        (m.command, m.shift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn a_new_scale_keeps_the_arrangement() {
        let mut l = Layout::new(pos2(300.0, 200.0));
        // Rearranged by the user: the library is loose, the playlist higher.
        l.rect[Win::Playlist.index()] = at(300.0, 492.0, 360.0, 400.0);
        l.rect[Win::Library.index()] = at(1000.0, 100.0, 320.0, 512.0);
        let r = l.rescaled(2.0);
        assert_eq!(r[0], at(150.0, 100.0, 360.0, 172.0));
        assert_eq!(r[1], at(150.0, 272.0, 360.0, 120.0));
        assert_eq!(r[2], at(150.0, 392.0, 360.0, 400.0));
        assert_eq!(r[3], at(500.0, 50.0, 320.0, 512.0), "stays where it was");
        // And back again, also before the first change has taken effect.
        let before = l.rect;
        l.pending_layout = Some(r);
        l.scale = 2.0;
        assert_eq!(l.rescaled(1.0), before);
    }

    #[test]
    fn windows_that_stick_out_are_moved_back() {
        let screen = at(0.0, 0.0, 1280.0, 700.0);
        let mut l = Layout::new(pos2(1000.0, 600.0));
        l.fit(screen);
        // 680 x 512 together.
        assert_eq!(l.rect[0].min, pos2(600.0, 188.0));
        assert_eq!(l.rect[3].max, pos2(1280.0, 700.0));
        // Inside: nothing moves.
        let before = l.rect;
        l.fit(screen);
        assert_eq!(l.rect, before);
        // Too tall for the screen: the player at least.
        l.rect[2].max.y = 5000.0;
        l.rect = l.rect.map(|r| r.translate(vec2(0.0, -300.0)));
        l.fit(screen);
        assert_eq!(l.rect[0].min, pos2(600.0, 0.0));
    }

    #[test]
    fn snapping_can_be_off_but_not_absurd() {
        let mut l = Layout::new(pos2(0.0, 0.0));
        for (set, get) in [
            (0.0, 0.0),
            (-3.0, 0.0),
            (2.0, 5.0),
            (18.0, 18.0),
            (99.0, 30.0),
        ] {
            l.set_threshold(set);
            assert_eq!(l.threshold(), get);
        }
        l.set_threshold(f32::NAN);
        assert_eq!(l.threshold(), 0.0);
    }
}
