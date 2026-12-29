// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Spike 4 (v1.1): internet radio through FFmpeg alone. No sound: it
//! connects, decodes, and reports how the audio and the titles arrive.
//!
//! Usage:
//!   spike_radio [--seconds N] [--cancel MS] [--timeout S] [--reconnect] URL...
//!
//!   --cancel MS   gives up after that time, as Stop would, and measures how
//!                 long FFmpeg takes to let go
//!   --timeout S   a silent connection counts as broken after this (10)
//!   --reconnect   FFmpeg's own reconnecting
//!
//! Throwaway code, all addresses at the same time, one thread each.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ffmpeg::{Dictionary, Packet, frame, media};
use ffmpeg_next as ffmpeg;

#[derive(Clone)]
struct Options {
    seconds: f64,
    cancel: Option<u64>,
    timeout: u64,
    reconnect: bool,
}

fn listen(url: &str, o: &Options) -> String {
    let start = Instant::now();
    let at = || start.elapsed().as_secs_f64();
    let cancelled = Arc::new(AtomicBool::new(false));
    if let Some(ms) = o.cancel {
        let c = cancelled.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(ms));
            c.store(true, Ordering::Relaxed);
        });
    }
    let mut d = Dictionary::new();
    // Microseconds; for connecting and for every read.
    d.set("rw_timeout", &(o.timeout * 1_000_000).to_string());
    d.set("icy", "1");
    if o.reconnect {
        d.set("reconnect", "1");
        d.set("reconnect_streamed", "1");
        d.set("reconnect_at_eof", "1");
        d.set("reconnect_on_network_error", "1");
        d.set("reconnect_delay_max", "4");
    }
    let mut out = format!("== {url}\n");
    let c = cancelled.clone();
    let opened = ffmpeg::format::input_with_interrupt_and_dictionary(
        url,
        move || c.load(Ordering::Relaxed),
        d,
    );
    let mut input = match opened {
        Ok(i) => i,
        Err(e) => return out + &format!("   {:6.2} s  not opened: {e}\n", at()),
    };
    let Some(stream) = input.streams().best(media::Type::Audio) else {
        return out + "   no audio\n";
    };
    let index = stream.index();
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().audio())
        .expect("decoder");
    out += &format!(
        "   {:6.2} s  opened: {} / {}, {} Hz, duration {}\n",
        at(),
        input.format().name(),
        decoder
            .codec()
            .map(|c| c.name().to_owned())
            .unwrap_or_default(),
        decoder.rate(),
        input.duration(),
    );
    for (k, v) in input.metadata().iter() {
        if ["icy-name", "icy-genre", "icy-br", "icy-url"].contains(&k) {
            out += &format!("             {k}: {v}\n");
        }
    }

    let mut title = String::new();
    let mut packet = Packet::empty();
    let mut pcm = frame::Audio::empty();
    // Seconds of audio so far, when the first came, and the most that
    // playing in real time would have needed in advance.
    let (mut audio, mut first, mut needed) = (0.0f64, None::<f64>, 0.0f64);
    let (mut burst, mut errors) = (None, 0);
    while at() < o.seconds {
        if let Err(e) = packet.read(&mut input) {
            if e == ffmpeg::Error::InvalidData {
                errors += 1;
                continue;
            }
            out += &format!("   {:6.2} s  reading ended: {e}\n", at());
            break;
        }
        let meta = input.metadata();
        let now = meta.get("StreamTitle").unwrap_or_default();
        if now != title {
            title = now.to_owned();
            out += &format!("   {:6.2} s  title: {title:?}\n", at());
        }
        if packet.stream() != index || decoder.send_packet(&packet).is_err() {
            continue;
        }
        while decoder.receive_frame(&mut pcm).is_ok() {
            let t = at();
            let first = *first.get_or_insert(t);
            needed = needed.max(t - first - audio);
            audio += pcm.samples() as f64 / f64::from(pcm.rate().max(1));
            if t - first > 2.0 && burst.is_none() {
                burst = Some(audio - (t - first));
            }
        }
    }
    if let Some(ms) = o.cancel {
        out += &format!(
            "   let go {:.0} ms after the cancel\n",
            at() * 1000.0 - ms as f64
        );
    }
    let first = first.unwrap_or(0.0);
    out + &format!(
        "   first audio {first:.2} s; {audio:.1} s of audio in {:.1} s; ahead after 2 s: {:.1} s; \
         needed in advance: {needed:.2} s; bad packets {errors}\n",
        at() - first,
        burst.unwrap_or(0.0),
    )
}

fn main() {
    let mut o = Options {
        seconds: 20.0,
        cancel: None,
        timeout: 10,
        reconnect: false,
    };
    let mut urls = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => o.seconds = args.next().unwrap().parse().unwrap(),
            "--cancel" => o.cancel = Some(args.next().unwrap().parse().unwrap()),
            "--timeout" => o.timeout = args.next().unwrap().parse().unwrap(),
            "--reconnect" => o.reconnect = true,
            _ => urls.push(a),
        }
    }
    ffmpeg::init().unwrap();
    ffmpeg::log::set_level(ffmpeg::log::Level::Fatal);
    let threads: Vec<_> = urls
        .into_iter()
        .map(|u| {
            let o = o.clone();
            thread::spawn(move || listen(&u, &o))
        })
        .collect();
    for t in threads {
        println!("{}", t.join().unwrap());
    }
}
