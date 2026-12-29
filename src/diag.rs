// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Diagnostics, off unless `LAMA_TRACE=<file>` is set: how regularly the
//! player window gets its passes while playing (the visualizer and clock
//! depend on it), and what makes the other windows repaint. Written to the
//! file when the app closes.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::ui::chrome::Win;

struct Trace {
    path: PathBuf,
    /// Last player pass while playing.
    last: Option<Instant>,
    gaps: Vec<Duration>,
    /// Since the last player pass: passes of the other windows, and `logic`
    /// runs with no `ui` after them (eframe's "logic only" passes).
    child_passes: u32,
    logic_only: u32,
    ui_seen: bool,
    /// Long gaps, with what happened in them.
    notes: Vec<String>,
    /// Repaint causes of the other windows (egui's file:line), counted.
    causes: BTreeMap<String, u32>,
}

static TRACE: Mutex<Option<Trace>> = Mutex::new(None);

pub fn init() {
    if let Some(path) = std::env::var_os("LAMA_TRACE") {
        *TRACE.lock().unwrap() = Some(Trace {
            path: PathBuf::from(path),
            last: None,
            gaps: Vec::new(),
            child_passes: 0,
            logic_only: 0,
            ui_seen: true,
            notes: Vec::new(),
            causes: BTreeMap::new(),
        });
    }
}

fn with(f: impl FnOnce(&mut Trace)) {
    if let Some(t) = TRACE.lock().unwrap().as_mut() {
        f(t);
    }
}

pub fn player_logic() {
    with(|t| {
        if !t.ui_seen {
            t.logic_only += 1;
        }
        t.ui_seen = false;
    });
}

pub fn player_ui(playing: bool) {
    with(|t| {
        let now = Instant::now();
        t.ui_seen = true;
        if playing && let Some(last) = t.last {
            let gap = now - last;
            t.gaps.push(gap);
            if gap > Duration::from_millis(60) {
                t.notes.push(format!(
                    "gap {:.0} ms: other windows' passes {}, logic only {}",
                    gap.as_secs_f64() * 1000.0,
                    t.child_passes,
                    t.logic_only
                ));
            }
        }
        t.child_passes = 0;
        t.logic_only = 0;
        t.last = playing.then_some(now);
    });
}

pub fn child_pass(ctx: &egui::Context, win: Win) {
    with(|t| {
        t.child_passes += 1;
        for c in ctx.repaint_causes() {
            *t.causes.entry(format!("{win:?} {c:?}")).or_default() += 1;
        }
    });
}

pub fn write(underruns: u64) {
    with(|t| {
        let mut ms: Vec<f64> = t.gaps.iter().map(|g| g.as_secs_f64() * 1000.0).collect();
        ms.sort_by(f64::total_cmp);
        let n = ms.len();
        let pick = |q: f64| {
            ms.get(((n as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0.0)
        };
        let over = |limit: f64| ms.iter().filter(|&&g| g > limit).count();
        let mut text = format!(
            "player passes while playing: {n}\n\
             gap median {:.1} ms, p95 {:.1} ms, p99 {:.1} ms, max {:.1} ms\n\
             gaps > 50 ms: {}, > 100 ms: {}, > 250 ms: {}\n\
             sound ran out: {underruns} times\n\n",
            pick(0.5),
            pick(0.95),
            pick(0.99),
            pick(1.0),
            over(50.0),
            over(100.0),
            over(250.0),
        );
        text += &t.notes.join("\n");
        text += "\n\nrepaint causes of the other windows:\n";
        for (cause, count) in &t.causes {
            text += &format!("{count:6} {cause}\n");
        }
        let _ = std::fs::write(&t.path, text);
    });
}
