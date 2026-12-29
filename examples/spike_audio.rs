// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Spike 2: FFmpeg decoding -> resampling -> ~100 ms lock-free ring buffer
//! -> cpal (WASAPI shared mode).
//!
//! Usage:
//!   spike_audio <file>...            play the files back to back, as one
//!                                    continuous stream (no gap between them)
//!   spike_audio --check <file>...    decode only, as fast as possible, and
//!                                    report what was found
//!
//! The output callback only copies from the ring buffer and applies the
//! volume: no allocation, no locks, no I/O (SPEC §3).
//!
//! Throwaway code: the decoder thread and the callback shape are what the
//! player will grow from.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type as SampleType;
use ffmpeg::{ChannelLayout, frame, media};
use ffmpeg_next as ffmpeg;

/// Ring buffer length (SPEC §5: about 100 ms).
const BUFFER: Duration = Duration::from_millis(100);
/// Output volume, applied in the callback.
const VOLUME: f32 = 1.0;

/// What the device wants; everything is converted to this.
#[derive(Clone, Copy)]
struct OutFormat {
    rate: u32,
    channels: u16,
}

/// Facts about one decoded file.
struct Report {
    container: String,
    codec: String,
    rate: u32,
    channels: u16,
    container_duration: Duration,
    decoded_frames: u64,
    /// Frames that could not be converted.
    errors: u64,
}

/// Decodes `path` and hands interleaved f32 samples in `out` format to `sink`.
fn decode_file(
    path: &Path,
    out: OutFormat,
    mut sink: impl FnMut(&[f32]),
) -> Result<Report, ffmpeg::Error> {
    let mut input = ffmpeg::format::input(path)?;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or(ffmpeg::Error::StreamNotFound)?;
    let stream_index = stream.index();
    let codec_ctx = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?;
    let mut decoder = codec_ctx.decoder().audio()?;

    let out_layout = ChannelLayout::default(i32::from(out.channels));
    let out_sample = Sample::F32(SampleType::Packed);

    let mut report = Report {
        container: input.format().name().to_owned(),
        codec: decoder
            .codec()
            .map(|c| c.name().to_owned())
            .unwrap_or_default(),
        rate: decoder.rate(),
        channels: decoder.channels(),
        container_duration: Duration::from_micros(input.duration().max(0) as u64),
        decoded_frames: 0,
        errors: 0,
    };

    let mut emit = |resampled: &frame::Audio, report: &mut Report| {
        let n = resampled.samples() * usize::from(out.channels);
        let bytes = &resampled.data(0)[..n * 4];
        let samples: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        report.decoded_frames += resampled.samples() as u64;
        sink(&samples);
    };

    // The resampler is built from the first real frame, not from the codec
    // parameters: many files (16-bit WAV, AIFF, WMA) only know their channel
    // layout once frames come out, and a resampler set up for "unknown
    // layout" rejects every frame. It is rebuilt if the input format changes.
    let mut resampler: Option<(
        ffmpeg::software::resampling::Context,
        (Sample, ChannelLayout, u32),
    )> = None;
    let mut decoded = frame::Audio::empty();
    let mut drain = |decoder: &mut ffmpeg::decoder::Audio, report: &mut Report| {
        while decoder.receive_frame(&mut decoded).is_ok() {
            // "Unspecified order, N channels" (16-bit WAV, AIFF, WMA): swresample
            // turns it into the default layout internally and would then see
            // every frame as a format change. Give the frame that layout.
            let mut layout = decoded.channel_layout();
            if layout.bits() == 0 {
                layout = ChannelLayout::default(i32::from(decoded.channels()));
                decoded.set_channel_layout(layout);
            }
            let key = (decoded.format(), layout, decoded.rate());
            if resampler.as_ref().is_none_or(|(_, k)| *k != key) {
                match ffmpeg::software::resampling::Context::get(
                    key.0, key.1, key.2, out_sample, out_layout, out.rate,
                ) {
                    Ok(r) => resampler = Some((r, key)),
                    Err(e) => {
                        eprintln!("  resampler: {e}");
                        report.errors += 1;
                        continue;
                    }
                }
            }
            let (r, _) = resampler.as_mut().expect("just set");
            // Room for upsampling (e.g. 44.1 -> 48 kHz): ffmpeg-next would
            // size the output like the input and keep the rest pending.
            let capacity = (decoded.samples() as u64 * u64::from(out.rate))
                .div_ceil(u64::from(key.2.max(1))) as usize
                + 256;
            let mut resampled = frame::Audio::new(out_sample, capacity, out_layout);
            match r.run(&decoded, &mut resampled) {
                Ok(_) => emit(&resampled, report),
                Err(e) => {
                    if report.errors == 0 {
                        eprintln!("  resampling: {e}");
                    }
                    report.errors += 1;
                }
            }
        }
    };

    for (stream, packet) in input.packets() {
        if stream.index() == stream_index && decoder.send_packet(&packet).is_ok() {
            drain(&mut decoder, &mut report);
        }
    }
    decoder.send_eof()?;
    drain(&mut decoder, &mut report);
    // Whatever the resampler still holds.
    if let Some((r, _)) = resampler.as_mut() {
        loop {
            let mut rest = frame::Audio::new(out_sample, 4096, out_layout);
            match r.flush(&mut rest) {
                Ok(_) if rest.samples() > 0 => emit(&rest, &mut report),
                _ => break,
            }
        }
    }
    Ok(report)
}

fn print_report(path: &Path, r: &Report, out: OutFormat, took: Duration) {
    let decoded = Duration::from_secs_f64(r.decoded_frames as f64 / f64::from(out.rate));
    // A decode that comes out much shorter than the container says is a bug,
    // not a success.
    let short = r.container_duration.as_secs_f64() - decoded.as_secs_f64() > 0.25;
    let verdict = if short || r.errors > 0 {
        "UWAGA"
    } else {
        "OK   "
    };
    println!(
        "{verdict} {}  [{} / {}, {} Hz, {} ch]  kontener {:.2} s, zdekodowane {:.2} s, błędy {}, w {:.0} ms",
        path.display(),
        r.container,
        r.codec,
        r.rate,
        r.channels,
        r.container_duration.as_secs_f64(),
        decoded.as_secs_f64(),
        r.errors,
        took.as_secs_f64() * 1000.0
    );
}

fn check(files: &[String]) {
    let out = OutFormat {
        rate: 48_000,
        channels: 2,
    };
    for f in files {
        let path = Path::new(f);
        let start = Instant::now();
        match decode_file(path, out, |_| {}) {
            Ok(r) => print_report(path, &r, out, start.elapsed()),
            Err(e) => println!("BŁĄD  {}  {e}", path.display()),
        }
    }
}

fn play(files: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("brak domyślnego urządzenia wyjściowego")?;
    let config = device.default_output_config()?;
    if config.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!(
            "urządzenie chce {:?}, test obsługuje tylko f32",
            config.sample_format()
        )
        .into());
    }
    let config: cpal::StreamConfig = config.into();
    let out = OutFormat {
        rate: config.sample_rate,
        channels: config.channels,
    };
    println!(
        "wyjście: {} Hz, {} ch, f32 (WASAPI, tryb współdzielony)",
        out.rate, out.channels
    );

    let capacity =
        (out.rate as usize * usize::from(out.channels) * BUFFER.as_millis() as usize) / 1000;
    let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(capacity);

    let played = Arc::new(AtomicU64::new(0)); // frames sent to the device
    let underruns = Arc::new(AtomicU64::new(0));
    let decoder_done = Arc::new(AtomicBool::new(false));
    let written_total = Arc::new(AtomicU64::new(0)); // frames pushed by the decoder

    // --- Output callback: copy, apply volume, count. Nothing else. ---
    let stream = {
        let played = played.clone();
        let underruns = underruns.clone();
        let decoder_done = decoder_done.clone();
        let channels = usize::from(out.channels);
        device.build_output_stream::<f32, _, _>(
            config,
            move |data: &mut [f32], _| {
                let take = data.len().min(consumer.slots());
                if take > 0
                    && let Ok(chunk) = consumer.read_chunk(take)
                {
                    let (a, b) = chunk.as_slices();
                    data[..a.len()].copy_from_slice(a);
                    data[a.len()..take].copy_from_slice(b);
                    chunk.commit_all();
                }
                for s in &mut data[..take] {
                    *s *= VOLUME;
                }
                data[take..].fill(0.0);
                if take < data.len() && !decoder_done.load(Ordering::Relaxed) {
                    underruns.fetch_add(1, Ordering::Relaxed);
                }
                played.fetch_add((take / channels) as u64, Ordering::Relaxed);
            },
            |e| eprintln!("błąd strumienia: {e}"),
            None,
        )?
    };

    // --- Decoder thread: files back to back into one continuous stream. ---
    // (frame at which the file starts, file name), sent before decoding it.
    let (tx_track, rx_track) = mpsc::channel::<(u64, String)>();
    let decoder = {
        let decoder_done = decoder_done.clone();
        let written_total = written_total.clone();
        thread::spawn(move || {
            let mut written: u64 = 0; // frames pushed so far
            for f in files {
                let path = Path::new(&f);
                let start_frame = written;
                let _ = tx_track.send((start_frame, f.clone()));
                let result = decode_file(path, out, |mut samples| {
                    written += (samples.len() / usize::from(out.channels)) as u64;
                    while !samples.is_empty() {
                        let n = samples.len().min(producer.slots());
                        if n == 0 {
                            thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        let mut chunk = producer.write_chunk(n).expect("slots checked");
                        let (a, b) = chunk.as_mut_slices();
                        a.copy_from_slice(&samples[..a.len()]);
                        b.copy_from_slice(&samples[a.len()..n]);
                        chunk.commit_all();
                        samples = &samples[n..];
                    }
                    written_total.store(written, Ordering::Relaxed);
                });
                match result {
                    Ok(r) => println!(
                        "  zdekodowany: {f}  [{} / {}, {} Hz, {} ch, {:.1} s, błędy {}]",
                        r.container,
                        r.codec,
                        r.rate,
                        r.channels,
                        r.container_duration.as_secs_f64(),
                        r.errors
                    ),
                    Err(e) => println!("BŁĄD  {f}  {e} (pomijam)"),
                }
            }
            decoder_done.store(true, Ordering::Relaxed);
        })
    };

    // Fill half of the buffer before the device starts pulling, so the very
    // first callback does not run dry.
    let prefill = (capacity / usize::from(out.channels) / 2) as u64;
    while written_total.load(Ordering::Relaxed) < prefill && !decoder_done.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(2));
    }
    stream.play()?;
    let started = Instant::now();
    let mut pending = Vec::new();
    let mut last_print = Duration::ZERO;
    loop {
        pending.extend(rx_track.try_iter());
        let pos = played.load(Ordering::Relaxed);
        pending.retain(|(start, name): &(u64, String)| {
            if pos >= *start {
                println!(
                    "▶ {name}  (od {:.2} s strumienia)",
                    *start as f64 / f64::from(out.rate)
                );
                false
            } else {
                true
            }
        });
        let done = decoder_done.load(Ordering::Relaxed);
        if done && pending.is_empty() && pos >= written_total.load(Ordering::Relaxed) {
            break;
        }
        let t = started.elapsed();
        if t - last_print >= Duration::from_secs(5) {
            last_print = t;
            println!(
                "  {:6.1} s zagrane, niedobory bufora: {}",
                pos as f64 / f64::from(out.rate),
                underruns.load(Ordering::Relaxed)
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    // Let the device play out what it still holds.
    thread::sleep(Duration::from_millis(200));
    decoder.join().ok();
    println!(
        "koniec: {:.1} s zagrane, niedobory bufora: {}",
        played.load(Ordering::Relaxed) as f64 / f64::from(out.rate),
        underruns.load(Ordering::Relaxed)
    );
    Ok(())
}

fn main() {
    ffmpeg::init().expect("FFmpeg init");
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--check") {
        args.remove(0);
        check(&args);
    } else if args.is_empty() {
        eprintln!("użycie: spike_audio [--check] <plik>...");
    } else if let Err(e) = play(args) {
        eprintln!("BŁĄD: {e}");
        std::process::exit(1);
    }
}
