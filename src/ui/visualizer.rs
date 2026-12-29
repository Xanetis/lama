// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The visualizer strip (SPEC section 10): frequency bars (green, yellow and
//! red at the top, with falling peak caps), an oscilloscope, or off. Click
//! to switch. Computed only while playing in a visible window.

use std::sync::Arc;

use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use super::theme::GREEN;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisMode {
    #[default]
    Bars,
    Scope,
    /// No longer offered (decision 30: bars and oscilloscope only); kept so
    /// older `stan.json` files still load. Treated as `Bars`.
    Off,
}

impl VisMode {
    /// Click on the strip: bars <-> oscilloscope.
    pub fn next(self) -> Self {
        match self {
            VisMode::Bars => VisMode::Scope,
            VisMode::Scope | VisMode::Off => VisMode::Bars,
        }
    }
}

const FFT_SIZE: usize = 2048;
const BARS: usize = 28;
const SEGMENTS: usize = 12;
/// Lowest and highest band edges, Hz.
const LOW_HZ: f32 = 40.0;
const HIGH_HZ: f32 = 16_000.0;
/// Level range shown, dB below full scale.
const RANGE_DB: f32 = 60.0;
/// How fast bars and peak caps fall, in strip heights per second.
const BAR_FALL: f32 = 2.2;
const PEAK_FALL: f32 = 0.6;
/// Peak caps stay up this long before falling, seconds.
const PEAK_HOLD: f32 = 0.35;
const SCOPE_SAMPLES: usize = 512;
/// The oscilloscope scales quiet signals up to fill the strip, by at most
/// this much (loud ones are scaled down to fit).
const SCOPE_MAX_GAIN: f32 = 6.0;

pub struct Visualizer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    window_sum: f32,
    /// Last `FFT_SIZE` samples played (mono).
    history: Vec<f32>,
    /// FFT bin ranges of the bars.
    bands: Vec<(usize, usize)>,
    levels: [f32; BARS],
    peaks: [f32; BARS],
    peak_age: [f32; BARS],
    scratch: Vec<Complex<f32>>,
    last_update: Option<f64>,
}

impl Visualizer {
    pub fn new(sample_rate: u32) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_SIZE);
        // Hann window.
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let x = i as f32 / (FFT_SIZE - 1) as f32;
                0.5 - 0.5 * (std::f32::consts::TAU * x).cos()
            })
            .collect();
        let window_sum = window.iter().sum();
        let bin_hz = sample_rate as f32 / FFT_SIZE as f32;
        let max_bin = FFT_SIZE / 2 - 1;
        let mut bands = Vec::with_capacity(BARS);
        let mut prev_end = 1;
        for b in 0..BARS {
            let edge = |k: usize| LOW_HZ * (HIGH_HZ / LOW_HZ).powf(k as f32 / BARS as f32);
            let lo = ((edge(b) / bin_hz).floor() as usize).clamp(1, max_bin);
            let hi = ((edge(b + 1) / bin_hz).ceil() as usize).clamp(1, max_bin);
            // Low bands narrower than a bin still get one of their own.
            let lo = lo.max(prev_end.min(max_bin));
            let hi = hi.max(lo + 1).min(max_bin + 1);
            prev_end = hi;
            bands.push((lo, hi));
        }
        Self {
            fft,
            window,
            window_sum,
            history: vec![0.0; FFT_SIZE],
            bands,
            levels: [0.0; BARS],
            peaks: [0.0; BARS],
            peak_age: [0.0; BARS],
            scratch: vec![Complex::default(); FFT_SIZE],
            last_update: None,
        }
    }

    /// Adds newly played samples (mono).
    pub fn push(&mut self, samples: &[f32]) {
        let n = samples.len().min(FFT_SIZE);
        self.history.drain(..n);
        self.history
            .extend_from_slice(&samples[samples.len() - n..]);
    }

    /// Back to silence (stop).
    pub fn clear(&mut self) {
        self.history.fill(0.0);
        self.levels = [0.0; BARS];
        self.peaks = [0.0; BARS];
        self.last_update = None;
    }

    /// Recomputes the bars at time `now` (seconds).
    pub fn update(&mut self, now: f64) {
        let dt = self
            .last_update
            .map_or(0.0, |t| (now - t).clamp(0.0, 0.25) as f32);
        self.last_update = Some(now);

        for (c, (s, w)) in self
            .scratch
            .iter_mut()
            .zip(self.history.iter().zip(&self.window))
        {
            *c = Complex::new(s * w, 0.0);
        }
        self.fft.process(&mut self.scratch);

        let norm = 2.0 / self.window_sum;
        for (b, &(lo, hi)) in self.bands.iter().enumerate() {
            let mag = self.scratch[lo..hi]
                .iter()
                .map(|c| c.norm())
                .fold(0.0f32, f32::max)
                * norm;
            let db = 20.0 * mag.max(1e-9).log10();
            let target = ((db + RANGE_DB) / RANGE_DB).clamp(0.0, 1.0);

            // Up at once, down gently.
            self.levels[b] = target.max(self.levels[b] - BAR_FALL * dt);
            if self.levels[b] >= self.peaks[b] {
                self.peaks[b] = self.levels[b];
                self.peak_age[b] = 0.0;
            } else {
                self.peak_age[b] += dt;
                if self.peak_age[b] > PEAK_HOLD {
                    self.peaks[b] = (self.peaks[b] - PEAK_FALL * dt).max(self.levels[b]);
                }
            }
        }
    }

    pub fn paint(&self, painter: &Painter, rect: Rect, mode: VisMode) {
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
        match mode {
            VisMode::Bars => self.paint_bars(painter, rect),
            VisMode::Scope => self.paint_scope(painter, rect),
            VisMode::Off => {}
        }
    }

    fn paint_bars(&self, painter: &Painter, rect: Rect) {
        let inner = rect.shrink(1.0);
        let bar_w = inner.width() / BARS as f32;
        let seg_h = inner.height() / SEGMENTS as f32;
        for b in 0..BARS {
            let x = inner.left() + b as f32 * bar_w;
            let lit = (self.levels[b] * SEGMENTS as f32).round() as usize;
            for seg in 0..lit.min(SEGMENTS) {
                let y = inner.bottom() - (seg + 1) as f32 * seg_h;
                let r = Rect::from_min_size(pos2(x + 1.0, y + 1.0), vec2(bar_w - 2.0, seg_h - 1.0));
                painter.rect_filled(r, CornerRadius::ZERO, segment_color(seg));
            }
            // Peak cap: a thin line that lingers above the bar.
            if self.peaks[b] > 0.02 {
                let y = inner.bottom() - self.peaks[b] * inner.height();
                let cap =
                    Rect::from_min_size(pos2(x + 1.0, y.max(inner.top())), vec2(bar_w - 2.0, 1.5));
                painter.rect_filled(cap, CornerRadius::ZERO, Color32::from_gray(200));
            }
        }
    }

    fn paint_scope(&self, painter: &Painter, rect: Rect) {
        let inner = rect.shrink(2.0);
        let samples = &self.history[FFT_SIZE - SCOPE_SAMPLES..];
        let mid = inner.center().y;
        let half = inner.height() / 2.0;
        // Fit the loudest sample of the window to ~90 % of the height.
        let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let gain = (0.9 / peak.max(1e-6)).clamp(0.5, SCOPE_MAX_GAIN);
        let points: Vec<Pos2> = samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let x = inner.left() + inner.width() * i as f32 / (SCOPE_SAMPLES - 1) as f32;
                pos2(x, mid - (s * gain).clamp(-1.0, 1.0) * half)
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(1.0, GREEN)));
    }
}

/// Green at the bottom, yellow, red at the top (SPEC section 10).
fn segment_color(seg: usize) -> Color32 {
    let t = seg as f32 / (SEGMENTS - 1) as f32;
    if t < 0.55 {
        GREEN
    } else if t < 0.85 {
        Color32::from_rgb(0xE8, 0xE0, 0x00)
    } else {
        Color32::from_rgb(0xF0, 0x30, 0x20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    fn loudest_bar(v: &Visualizer) -> usize {
        (0..BARS)
            .max_by(|&a, &b| v.levels[a].total_cmp(&v.levels[b]))
            .unwrap()
    }

    #[test]
    fn a_low_tone_lights_a_low_bar_and_a_high_tone_a_high_one() {
        let mut v = Visualizer::new(48_000);
        v.push(&sine(100.0, 48_000, FFT_SIZE));
        v.update(0.0);
        let low = loudest_bar(&v);
        assert!(low < BARS / 4, "100 Hz in bar {low}");

        let mut v = Visualizer::new(48_000);
        v.push(&sine(8_000.0, 48_000, FFT_SIZE));
        v.update(0.0);
        let high = loudest_bar(&v);
        assert!(high > BARS * 3 / 4, "8 kHz in bar {high}");
    }

    #[test]
    fn bars_fall_gently_after_silence() {
        let mut v = Visualizer::new(48_000);
        v.push(&sine(1_000.0, 48_000, FFT_SIZE));
        v.update(0.0);
        let b = loudest_bar(&v);
        let up = v.levels[b];
        assert!(up > 0.8);
        v.push(&vec![0.0; FFT_SIZE]);
        v.update(0.1);
        let down = v.levels[b];
        assert!(down < up && down > up - 0.3, "{up} -> {down}");
        assert!(v.peaks[b] >= up - 1e-6, "the peak cap holds a moment");
    }

    #[test]
    fn bands_cover_the_range_without_gaps() {
        let v = Visualizer::new(44_100);
        for w in v.bands.windows(2) {
            assert!(w[0].1 <= w[1].0 + 1, "{:?}", w);
            assert!(w[0].0 < w[0].1);
        }
    }
}
