// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! What comes out of a Suno link, without playing it: loudness per second,
//! never the sound itself.
//!
//!     cargo run --release --example suno_listen -- ADDRESS [START] [SECONDS] [RATE]
//!
//! Several addresses go with commas between them. A fifth word `pause` stops
//! taking for 8 s in the middle, `skip` gives those between the first and the last 0.3 s each.

use std::time::{Duration, Instant};

use lama::audio::OutFormat;
use lama::audio::remote::{Remote, Step};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, or: f64| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(or);
    let out = OutFormat {
        rate: number(3, 48_000.0) as u32,
        channels: 2,
    };
    let t0 = Instant::now();
    let now = || t0.elapsed().as_secs_f32();
    let skip = a.get(4).is_some_and(|w| w == "skip");
    let addresses: Vec<&str> = a[0].split(',').collect();
    for (i, address) in addresses.iter().enumerate() {
        let last = i + 1 == addresses.len();
        let seconds = if skip && i > 0 && !last {
            0.3
        } else {
            number(2, 12.0)
        };
        let start = Duration::from_secs_f64(number(1, 0.0));
        let mut remote = Remote::open(address, start, out);
        println!("{:6.2} asked for {address}", now());
        let (mut buf, mut second, mut waits, mut total) = (vec![], vec![], 0, 0usize);
        let began = Instant::now();
        let mut paused = a.get(4).is_none_or(|w| w != "pause");
        while began.elapsed().as_secs_f64() < seconds {
            if !paused && total > 4 * out.rate as usize {
                paused = true;
                println!("{:6.2} pause", now());
                std::thread::sleep(Duration::from_secs(8));
                println!("{:6.2} on", now());
            }
            buf.clear();
            match remote.next(&mut buf) {
                Step::Audio => {
                    total += buf.len() / 2;
                    second.extend_from_slice(&buf);
                    // As the engine does: no faster than it is heard.
                    std::thread::sleep(Duration::from_secs_f64(
                        buf.len() as f64 / 2.0 / f64::from(out.rate) * 0.9,
                    ));
                }
                Step::Info(i) => println!("{:6.2} {i:?}", now()),
                Step::Wait => waits += 1,
                Step::End => {
                    println!("{:6.2} the end", now());
                    break;
                }
                Step::Failed(p) => {
                    println!("{:6.2} failed: {p:?}", now());
                    break;
                }
            }
            if second.len() >= out.rate as usize * 2 {
                let power: f32 = second.iter().map(|v| v * v).sum::<f32>() / second.len() as f32;
                let peak = second.iter().fold(0f32, |m, v| m.max(v.abs()));
                println!(
                    "{:6.2} rms {:.4} peak {peak:.4}, waits {waits}",
                    now(),
                    power.sqrt()
                );
                second.clear();
            }
        }
        println!(
            "{:6.2} {:.2} s of sound",
            now(),
            total as f64 / f64::from(out.rate)
        );
    }
}
