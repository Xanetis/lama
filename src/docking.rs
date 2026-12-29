// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Winamp-style magnetic docking: pure geometry, no windowing.
//!
//! All rectangles are outer window rectangles in global screen coordinates
//! (egui points).

use eframe::egui::{Rect, Vec2};

/// Two edges closer than this (in points) count as touching.
pub const TOUCH_EPS: f32 = 1.0;

/// Length of the overlap of the ranges `[a0, a1]` and `[b0, b1]` (negative = gap).
fn overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}

/// Keeps the candidate offset with the smallest magnitude within `threshold`.
fn consider(best: &mut Option<f32>, candidate: f32, threshold: f32) {
    if candidate.abs() <= threshold && best.is_none_or(|b| candidate.abs() < b.abs()) {
        *best = Some(candidate);
    }
}

/// Per-axis snap offsets for one moving rectangle (`None` = nothing to snap to).
fn snap_axes(
    moving: Rect,
    others: &[Rect],
    screen: Option<Rect>,
    threshold: f32,
) -> (Option<f32>, Option<f32>) {
    let (mut dx, mut dy) = (None, None);
    let m = moving;
    for o in others {
        let y_near = overlap(m.top(), m.bottom(), o.top(), o.bottom()) > -threshold;
        let x_near = overlap(m.left(), m.right(), o.left(), o.right()) > -threshold;

        // Side by side: our left edge to its right edge and vice versa.
        if y_near {
            consider(&mut dx, o.right() - m.left(), threshold);
            consider(&mut dx, o.left() - m.right(), threshold);
        }
        // Stacked: our top edge to its bottom edge and vice versa.
        if x_near {
            consider(&mut dy, o.bottom() - m.top(), threshold);
            consider(&mut dy, o.top() - m.bottom(), threshold);
        }
        // When stacked, also line up the left and right edges.
        let stacked =
            (m.top() - o.bottom()).abs() <= threshold || (m.bottom() - o.top()).abs() <= threshold;
        if stacked && x_near {
            consider(&mut dx, o.left() - m.left(), threshold);
            consider(&mut dx, o.right() - m.right(), threshold);
        }
        // When side by side, also line up the top and bottom edges.
        let side_by_side =
            (m.left() - o.right()).abs() <= threshold || (m.right() - o.left()).abs() <= threshold;
        if side_by_side && y_near {
            consider(&mut dy, o.top() - m.top(), threshold);
            consider(&mut dy, o.bottom() - m.bottom(), threshold);
        }
    }
    if let Some(s) = screen {
        consider(&mut dx, s.left() - m.left(), threshold);
        consider(&mut dx, s.right() - m.right(), threshold);
        consider(&mut dy, s.top() - m.top(), threshold);
        consider(&mut dy, s.bottom() - m.bottom(), threshold);
    }
    (dx, dy)
}

/// Offset to add to a group of rectangles that move together so that the
/// group sticks to the nearest edge of `others` or of the screen.
pub fn snap_group_offset(
    moving: &[Rect],
    others: &[Rect],
    screen: Option<Rect>,
    threshold: f32,
) -> Vec2 {
    let (mut dx, mut dy) = (None, None);
    for &r in moving {
        let (x, y) = snap_axes(r, others, screen, threshold);
        if let Some(x) = x {
            consider(&mut dx, x, threshold);
        }
        if let Some(y) = y {
            consider(&mut dy, y, threshold);
        }
    }
    Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0))
}

/// Which edges of a window a resize moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// Best snap offset for one moving edge at `pos`, among `candidates`.
fn snap_edge(pos: f32, candidates: &[f32], threshold: f32) -> f32 {
    let mut best = None;
    for &c in candidates {
        consider(&mut best, c - pos, threshold);
    }
    best.unwrap_or(0.0)
}

/// Rectangle `r` being resized by `edges`, after its moving edges stick to
/// the nearest edge of `others` or of the screen (lining up with a window
/// beside it included), never below `min` size.
pub fn snap_resize(
    r: Rect,
    edges: Edges,
    min: Vec2,
    others: &[Rect],
    screen: Option<Rect>,
    threshold: f32,
) -> Rect {
    // Vertical edges stick to vertical edges of windows level with us,
    // horizontal edges to horizontal edges of windows above, below or beside.
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for o in others {
        if overlap(r.top(), r.bottom(), o.top(), o.bottom()) > -threshold {
            xs.extend([o.left(), o.right()]);
        }
        if overlap(r.left(), r.right(), o.left(), o.right()) > -threshold {
            ys.extend([o.top(), o.bottom()]);
        }
    }
    if let Some(s) = screen {
        xs.extend([s.left(), s.right()]);
        ys.extend([s.top(), s.bottom()]);
    }

    let mut out = r;
    if edges.left {
        out.min.x += snap_edge(r.left(), &xs, threshold);
        out.min.x = out.min.x.min(out.max.x - min.x);
    }
    if edges.right {
        out.max.x += snap_edge(r.right(), &xs, threshold);
        out.max.x = out.max.x.max(out.min.x + min.x);
    }
    if edges.top {
        out.min.y += snap_edge(r.top(), &ys, threshold);
        out.min.y = out.min.y.min(out.max.y - min.y);
    }
    if edges.bottom {
        out.max.y += snap_edge(r.bottom(), &ys, threshold);
        out.max.y = out.max.y.max(out.min.y + min.y);
    }
    out
}

/// Whether two rectangles share a piece of an edge (touching corners do not count).
pub fn touching(a: Rect, b: Rect) -> bool {
    let side_by_side = ((a.right() - b.left()).abs() <= TOUCH_EPS
        || (a.left() - b.right()).abs() <= TOUCH_EPS)
        && overlap(a.top(), a.bottom(), b.top(), b.bottom()) > TOUCH_EPS;
    let stacked = ((a.bottom() - b.top()).abs() <= TOUCH_EPS
        || (a.top() - b.bottom()).abs() <= TOUCH_EPS)
        && overlap(a.left(), a.right(), b.left(), b.right()) > TOUCH_EPS;
    side_by_side || stacked
}

/// Indices of all windows connected to `root` through touching edges,
/// `root` first. `None` marks a closed window.
pub fn docked_group(rects: &[Option<Rect>], root: usize) -> Vec<usize> {
    let mut group = vec![root];
    let mut i = 0;
    while i < group.len() {
        let Some(current) = rects[group[i]] else {
            i += 1;
            continue;
        };
        for (j, r) in rects.iter().enumerate() {
            if let Some(r) = r
                && !group.contains(&j)
                && touching(current, *r)
            {
                group.push(j);
            }
        }
        i += 1;
    }
    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn snaps_to_right_edge_within_threshold() {
        let other = r(0.0, 0.0, 100.0, 100.0);
        let moving = r(112.0, 10.0, 50.0, 50.0);
        let off = snap_group_offset(&[moving], &[other], None, 18.0);
        assert_eq!(off.x, -12.0);
        // Side by side, the top edges line up too (10 < threshold).
        assert_eq!(off.y, -10.0);
    }

    #[test]
    fn side_by_side_without_alignment_when_tops_far() {
        let other = r(0.0, 0.0, 100.0, 100.0);
        let moving = r(105.0, 40.0, 50.0, 30.0);
        let off = snap_group_offset(&[moving], &[other], None, 18.0);
        assert_eq!(off, vec2(-5.0, 0.0));
    }

    #[test]
    fn no_snap_beyond_threshold() {
        let other = r(0.0, 0.0, 100.0, 100.0);
        let moving = r(130.0, 10.0, 50.0, 50.0);
        assert_eq!(
            snap_group_offset(&[moving], &[other], None, 18.0),
            Vec2::ZERO
        );
    }

    #[test]
    fn no_side_snap_when_far_apart_vertically() {
        let other = r(0.0, 0.0, 100.0, 100.0);
        let moving = r(105.0, 500.0, 50.0, 50.0);
        assert_eq!(
            snap_group_offset(&[moving], &[other], None, 18.0),
            Vec2::ZERO
        );
    }

    #[test]
    fn stacking_snaps_below_and_aligns_left_edges() {
        let other = r(100.0, 100.0, 300.0, 120.0);
        let moving = r(108.0, 230.0, 300.0, 200.0);
        let off = snap_group_offset(&[moving], &[other], None, 18.0);
        assert_eq!(off, vec2(-8.0, -10.0));
    }

    #[test]
    fn snaps_to_screen_edges() {
        let screen = r(0.0, 0.0, 1920.0, 1080.0);
        let moving = r(10.0, 1000.0, 100.0, 70.0);
        let off = snap_group_offset(&[moving], &[], Some(screen), 18.0);
        assert_eq!(off, vec2(-10.0, 10.0));
    }

    #[test]
    fn group_snaps_by_its_closest_member() {
        let other = r(500.0, 0.0, 100.0, 400.0);
        let a = r(100.0, 0.0, 300.0, 100.0); // 100 away from `other`
        let b = r(100.0, 100.0, 395.0, 100.0); // 5 away from `other`
        let off = snap_group_offset(&[a, b], &[other], None, 18.0);
        assert_eq!(off.x, 5.0);
    }

    const BOTTOM: Edges = Edges {
        left: false,
        right: false,
        top: false,
        bottom: true,
    };
    const MIN: Vec2 = Vec2::new(200.0, 80.0);

    #[test]
    fn resized_bottom_lines_up_with_window_beside() {
        // Playlist under the player, library on the right down to y = 640.
        let library = r(560.0, 150.0, 320.0, 490.0);
        let playlist = r(200.0, 420.0, 360.0, 230.0); // bottom at 650
        let out = snap_resize(playlist, BOTTOM, MIN, &[library], None, 18.0);
        assert_eq!(out.bottom(), 640.0);
        assert_eq!(out.top(), 420.0, "top edge stays put");
    }

    #[test]
    fn resized_bottom_lets_go_beyond_threshold() {
        let library = r(560.0, 150.0, 320.0, 490.0);
        let playlist = r(200.0, 420.0, 360.0, 260.0); // bottom at 680
        let out = snap_resize(playlist, BOTTOM, MIN, &[library], None, 18.0);
        assert_eq!(out, playlist);
    }

    #[test]
    fn resized_right_edge_sticks_to_neighbour_and_screen() {
        let edges = Edges {
            right: true,
            ..Edges::default()
        };
        let other = r(600.0, 0.0, 100.0, 300.0);
        let out = snap_resize(r(0.0, 0.0, 590.0, 200.0), edges, MIN, &[other], None, 18.0);
        assert_eq!(out.right(), 600.0);

        let screen = r(0.0, 0.0, 1920.0, 1080.0);
        let out = snap_resize(
            r(1500.0, 0.0, 410.0, 200.0),
            edges,
            MIN,
            &[],
            Some(screen),
            18.0,
        );
        assert_eq!(out.right(), 1920.0);
    }

    #[test]
    fn resize_never_goes_below_minimum() {
        // Snapping the bottom (505) up to y = 490 would leave only 70 points.
        let other = r(400.0, 0.0, 100.0, 490.0);
        let out = snap_resize(
            r(0.0, 420.0, 400.0, 85.0),
            BOTTOM,
            MIN,
            &[other],
            None,
            18.0,
        );
        assert_eq!(out.height(), 80.0);
    }

    #[test]
    fn touching_edges_but_not_corners() {
        let a = r(0.0, 0.0, 100.0, 100.0);
        assert!(touching(a, r(100.0, 20.0, 50.0, 50.0)));
        assert!(touching(a, r(0.0, 100.0, 100.0, 50.0)));
        assert!(!touching(a, r(100.0, 100.0, 50.0, 50.0)), "corner only");
        assert!(!touching(a, r(103.0, 0.0, 50.0, 50.0)), "gap");
    }

    #[test]
    fn docked_group_follows_chains_and_skips_closed() {
        let player = Some(r(0.0, 0.0, 300.0, 100.0));
        let eq = Some(r(0.0, 100.0, 300.0, 100.0));
        let playlist = Some(r(0.0, 200.0, 300.0, 200.0));
        let library = Some(r(300.0, 0.0, 200.0, 400.0));
        let loose = Some(r(900.0, 900.0, 100.0, 100.0));
        let mut group = docked_group(&[player, eq, playlist, library, loose], 0);
        group.sort();
        assert_eq!(group, vec![0, 1, 2, 3]);

        // With the EQ closed the playlist is no longer connected to the player
        // through it, but still through the library.
        let mut group = docked_group(&[player, None, playlist, library, loose], 0);
        group.sort();
        assert_eq!(group, vec![0, 2, 3]);
    }
}
