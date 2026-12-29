// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The 10-band equalizer (SPEC section 5): Winamp's bands, +-12 dB, preamp
//! +-12 dB, RBJ biquads in f32. The outer bands are shelves (like the BASS
//! and TREBLE knobs of a hi-fi), the others peaking filters. A soft limiter
//! rounds peaks off just below full scale instead of hard clipping. Off or
//! flat: nothing is computed at all.
//!
//! Runs on the decoder thread, after resampling; changes take effect with
//! the ring buffer's delay (~100 ms, decision 20).

use serde::{Deserialize, Serialize};

pub const BANDS_HZ: [f32; 10] = [
    60.0, 170.0, 310.0, 600.0, 1_000.0, 3_000.0, 6_000.0, 12_000.0, 14_000.0, 16_000.0,
];
pub const BAND_LABELS: [&str; 10] = [
    "60", "170", "310", "600", "1k", "3k", "6k", "12k", "14k", "16k",
];
pub const MAX_DB: f32 = 12.0;
/// Bandwidth of the peaking bands.
const PEAK_Q: f32 = 1.2;
/// Shelf slope (1 = steepest without overshoot).
const SHELF_S: f32 = 1.0;
/// The soft limiter starts bending the signal here (about -1 dBFS).
const LIMIT_KNEE: f32 = 0.89;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands_db: [0.0; 10],
        }
    }
}

impl EqSettings {
    /// Nothing to do: off, or every slider at 0 dB.
    pub fn is_bypass(&self) -> bool {
        !self.enabled || (self.preamp_db == 0.0 && self.bands_db.iter().all(|&b| b == 0.0))
    }
}

/// A named setting: preamp and the ten bands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
}

/// Presets that come with the app.
pub fn built_in_presets() -> Vec<Preset> {
    let p = |name: &str, preamp_db: f32, bands_db: [f32; 10]| Preset {
        name: name.to_owned(),
        preamp_db,
        bands_db,
    };
    vec![
        p("Płasko", 0.0, [0.0; 10]),
        p(
            "Rock",
            -3.0,
            [5.0, 3.0, -3.0, -5.0, -2.0, 2.0, 5.0, 6.0, 6.0, 6.0],
        ),
        p(
            "Pop",
            -2.0,
            [-1.0, 3.0, 5.0, 5.0, 3.0, -1.0, -2.0, -2.0, -1.0, -1.0],
        ),
        p(
            "Klasyka",
            0.0,
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.0, -4.0, -4.0, -6.0],
        ),
        p(
            "Dance",
            -3.0,
            [6.0, 4.0, 1.0, 0.0, 0.0, -3.0, -4.0, -4.0, 0.0, 0.0],
        ),
        p(
            "Dużo basu",
            -4.0,
            [7.0, 6.0, 4.0, 1.0, 0.0, -2.0, -3.0, -4.0, -4.0, -4.0],
        ),
        p(
            "Dużo góry",
            -4.0,
            [-5.0, -5.0, -4.0, -1.0, 1.0, 4.0, 7.0, 8.0, 8.0, 8.0],
        ),
        p(
            "Wokal",
            -2.0,
            [-2.0, -3.0, -2.0, 1.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0],
        ),
        p(
            "Słuchawki",
            -4.0,
            [3.0, 6.0, 3.0, -2.0, -1.0, 1.0, 3.0, 5.0, 7.0, 8.0],
        ),
    ]
}

/// One biquad, transposed direct form II, coefficients normalised (a0 = 1).
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    /// RBJ "Audio EQ Cookbook" filters.
    fn new(kind: Kind, freq: f32, gain_db: f32, rate: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * (freq / rate).min(0.49);
        let (sin, cos) = w0.sin_cos();
        let (b0, b1, b2, a0, a1, a2) = match kind {
            Kind::Peak => {
                let alpha = sin / (2.0 * PEAK_Q);
                (
                    1.0 + alpha * a,
                    -2.0 * cos,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos,
                    1.0 - alpha / a,
                )
            }
            Kind::LowShelf | Kind::HighShelf => {
                let alpha = sin / 2.0 * ((a + 1.0 / a) * (1.0 / SHELF_S - 1.0) + 2.0).sqrt();
                let k = 2.0 * a.sqrt() * alpha;
                if kind == Kind::LowShelf {
                    (
                        a * ((a + 1.0) - (a - 1.0) * cos + k),
                        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                        a * ((a + 1.0) - (a - 1.0) * cos - k),
                        (a + 1.0) + (a - 1.0) * cos + k,
                        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                        (a + 1.0) + (a - 1.0) * cos - k,
                    )
                } else {
                    (
                        a * ((a + 1.0) + (a - 1.0) * cos + k),
                        -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                        a * ((a + 1.0) + (a - 1.0) * cos - k),
                        (a + 1.0) - (a - 1.0) * cos + k,
                        2.0 * ((a - 1.0) - (a + 1.0) * cos),
                        (a + 1.0) - (a - 1.0) * cos - k,
                    )
                }
            }
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    #[inline]
    fn run(&self, x: f32, z: &mut [f32; 2]) -> f32 {
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    LowShelf,
    Peak,
    HighShelf,
}

fn band_kind(band: usize) -> Kind {
    match band {
        0 => Kind::LowShelf,
        9 => Kind::HighShelf,
        _ => Kind::Peak,
    }
}

/// Applies the equalizer to interleaved f32 audio.
pub struct EqProcessor {
    rate: f32,
    channels: usize,
    bypass: bool,
    preamp: f32,
    /// Only the bands not at 0 dB.
    filters: Vec<Biquad>,
    /// Filter memory: [filter][channel].
    state: Vec<Vec<[f32; 2]>>,
}

impl EqProcessor {
    pub fn new(rate: u32, channels: u16) -> Self {
        Self {
            rate: rate as f32,
            channels: usize::from(channels).max(1),
            bypass: true,
            preamp: 1.0,
            filters: Vec::new(),
            state: Vec::new(),
        }
    }

    pub fn configure(&mut self, settings: &EqSettings) {
        self.bypass = settings.is_bypass();
        self.preamp = 10f32.powf(settings.preamp_db.clamp(-MAX_DB, MAX_DB) / 20.0);
        let filters: Vec<Biquad> = settings
            .bands_db
            .iter()
            .enumerate()
            .filter(|(_, g)| **g != 0.0)
            .map(|(b, g)| {
                Biquad::new(
                    band_kind(b),
                    BANDS_HZ[b],
                    g.clamp(-MAX_DB, MAX_DB),
                    self.rate,
                )
            })
            .collect();
        // Keep the memory when only the gains change (no click while
        // dragging a slider); start afresh when the set of filters changes.
        if filters.len() != self.filters.len() {
            self.state = vec![vec![[0.0; 2]; self.channels]; filters.len()];
        }
        self.filters = filters;
    }

    /// Forget the filters' memory (a jump in the audio: seek, new track).
    pub fn reset(&mut self) {
        for f in &mut self.state {
            f.fill([0.0; 2]);
        }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        if self.bypass {
            return;
        }
        for frame in samples.chunks_exact_mut(self.channels) {
            for (ch, s) in frame.iter_mut().enumerate() {
                let mut x = *s * self.preamp;
                for (f, z) in self.filters.iter().zip(self.state.iter_mut()) {
                    x = f.run(x, &mut z[ch]);
                }
                *s = soft_limit(x);
            }
        }
    }
}

/// Leaves the signal alone below the knee and bends it smoothly towards
/// full scale above it, instead of clipping.
#[inline]
fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= LIMIT_KNEE {
        x
    } else {
        let room = 1.0 - LIMIT_KNEE;
        (LIMIT_KNEE + room * ((a - LIMIT_KNEE) / room).tanh()).copysign(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Steady-state gain in dB of a sine through the equalizer.
    fn gain_db(settings: &EqSettings, freq: f32) -> f32 {
        let mut eq = EqProcessor::new(RATE, 1);
        eq.configure(settings);
        let amp = 0.01; // well below the limiter
        let n = RATE as usize;
        let mut buf: Vec<f32> = (0..n)
            .map(|i| amp * (std::f32::consts::TAU * freq * i as f32 / RATE as f32).sin())
            .collect();
        eq.process(&mut buf);
        let tail = &buf[n / 2..];
        let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        20.0 * (peak / amp).log10()
    }

    fn one_band(band: usize, db: f32) -> EqSettings {
        let mut s = EqSettings {
            enabled: true,
            ..EqSettings::default()
        };
        s.bands_db[band] = db;
        s
    }

    #[test]
    fn flat_or_off_leaves_the_audio_untouched() {
        let mut eq = EqProcessor::new(RATE, 2);
        let orig: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.37).sin() * 0.99).collect();
        let mut buf = orig.clone();
        eq.configure(&EqSettings {
            enabled: true,
            ..EqSettings::default()
        });
        eq.process(&mut buf);
        assert_eq!(buf, orig, "flat");
        eq.configure(&EqSettings {
            enabled: false,
            preamp_db: 6.0,
            bands_db: [12.0; 10],
        });
        eq.process(&mut buf);
        assert_eq!(buf, orig, "off");
    }

    #[test]
    fn a_peaking_band_boosts_its_frequency_and_spares_others() {
        let s = one_band(4, 12.0); // 1 kHz
        let at = gain_db(&s, 1_000.0);
        assert!((at - 12.0).abs() < 0.5, "at 1 kHz: {at}");
        let far = gain_db(&s, 100.0);
        assert!(far.abs() < 1.0, "at 100 Hz: {far}");
        let cut = gain_db(&one_band(4, -12.0), 1_000.0);
        assert!((cut + 12.0).abs() < 0.5, "cut at 1 kHz: {cut}");
    }

    #[test]
    fn outer_bands_are_shelves() {
        let bass = one_band(0, 9.0);
        assert!((gain_db(&bass, 30.0) - 9.0).abs() < 1.0, "below 60 Hz");
        assert!(gain_db(&bass, 2_000.0).abs() < 0.5, "mids untouched");
        let treble = one_band(9, 9.0);
        assert!(
            (gain_db(&treble, 20_000.0) - 9.0).abs() < 1.5,
            "above 16 kHz"
        );
        assert!(gain_db(&treble, 1_000.0).abs() < 0.5, "mids untouched");
    }

    #[test]
    fn preamp_scales_and_the_limiter_never_exceeds_full_scale() {
        let s = EqSettings {
            enabled: true,
            preamp_db: -6.0,
            bands_db: [0.0; 10],
        };
        assert!((gain_db(&s, 1_000.0) + 6.0).abs() < 0.1);

        let mut eq = EqProcessor::new(RATE, 1);
        eq.configure(&one_band(0, 12.0));
        let mut loud: Vec<f32> = (0..RATE as usize)
            .map(|i| 0.9 * (std::f32::consts::TAU * 40.0 * i as f32 / RATE as f32).sin())
            .collect();
        eq.process(&mut loud);
        assert!(loud.iter().all(|s| s.abs() <= 1.0));
    }

    #[test]
    fn presets_stay_within_range() {
        for p in built_in_presets() {
            assert!(p.preamp_db.abs() <= MAX_DB, "{}", p.name);
            assert!(p.bands_db.iter().all(|b| b.abs() <= MAX_DB), "{}", p.name);
        }
    }
}
