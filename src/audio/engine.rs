// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Playback engine (SPEC §3 "Wątki", §5).
//!
//! - The decoder thread turns the queue into one continuous PCM stream:
//!   before a track ends it opens the next one and keeps writing, so there
//!   is no gap between tracks.
//! - The output callback (cpal, WASAPI shared mode) only copies from a
//!   ~100 ms lock-free ring buffer and applies the volume. No allocation,
//!   no locks, no I/O.
//! - A jump (other track, seek, stop) starts a new "session": the decoder
//!   creates a fresh ring buffer and hands its reading end to the callback
//!   through a small lock-free queue; the callback swaps it in and sends the
//!   old one back to the decoder thread to be freed there.
//! - Pause stops the device stream itself: no callbacks, no CPU.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};

use super::decode::{Decoder, OutFormat, TrackInfo};
use super::devices::{self, DeviceChoice};
use super::eq::{EqProcessor, EqSettings};
use super::remote::{Problem, Remote, Step, is_address};
use crate::lang;
use crate::log;
use crate::queue::EntryId;

/// Ring buffer length (SPEC §5).
pub const BUFFER: Duration = Duration::from_millis(100);
/// Samples kept for the visualizer (mono).
const VISUAL_CAPACITY: usize = 8192;
/// Volume slider range: 0 dB at the top, -50 dB just above silence.
const VOLUME_RANGE_DB: f32 = 50.0;

/// Given the queue entry that is about to end, the next one to play (id and
/// path), as the queue decides (repeat, shuffle, skipping unavailable
/// entries). Called on the decoder thread.
pub type NextTrack = Arc<dyn Fn(EntryId) -> Option<(EntryId, PathBuf)> + Send + Sync>;

/// Logarithmic volume curve (SPEC §5): slider 0..=1 to linear gain.
pub fn volume_to_gain(volume: f32) -> f32 {
    if volume <= 0.0 {
        0.0
    } else {
        10f32.powf(-VOLUME_RANGE_DB * (1.0 - volume.min(1.0)) / 20.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

/// The user's own file of what is behind an address, if there is one: played
/// instead, without the network. Called on the decoder thread, too.
pub type LocalFile = Arc<dyn Fn(&Path) -> Option<PathBuf> + Send + Sync>;

/// What the engine asks the app.
#[derive(Clone)]
pub struct Hooks {
    pub next: NextTrack,
    pub local: LocalFile,
}

/// What is playing, as of now.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: PlayState,
    /// Queue entry being heard (or last heard when stopped).
    pub track: Option<EntryId>,
    pub path: Option<PathBuf>,
    /// Place in the track; for internet radio how long it has been heard.
    pub position: Duration,
    pub info: Option<TrackInfo>,
    /// Silent because the network has not delivered yet.
    pub connecting: bool,
}

impl Status {
    /// Internet radio.
    pub fn live(&self) -> bool {
        self.info.as_ref().is_some_and(|i| i.live)
    }
}

/// A track's place in the current session's stream.
#[derive(Clone, Debug)]
struct Segment {
    start_frame: u64,
    track: EntryId,
    path: PathBuf,
    /// Where in the track the session started (after a seek).
    offset: Duration,
    info: TrackInfo,
}

#[derive(Default)]
struct Timeline {
    session: u64,
    /// The `Command::Play` this session answers.
    request: u64,
    segments: Vec<Segment>,
    /// Frames written into this session's ring buffer so far.
    written: u64,
    /// The decoder has nothing more for this session.
    done: bool,
    /// Queue entries that could not be opened or decoded.
    failed: Vec<EntryId>,
    /// Network addresses that did not play, and why.
    unreachable: Vec<(EntryId, Problem)>,
    /// The last segment waits for the network.
    waiting: bool,
}

/// Shared with the output callback: atomics only.
struct Shared {
    gain: AtomicU32,
    /// Session whose ring buffer the callback is reading.
    session: AtomicU64,
    /// Frames played in that session.
    played: AtomicU64,
    underruns: AtomicU64,
    /// Running dry is expected once the session has been fully decoded, and
    /// while the network has nothing to give.
    session_done: AtomicBool,
    /// Someone is watching the visualizer: hand samples over.
    visual_on: AtomicBool,
    /// Bumped on every equalizer change; the decoder thread compares.
    eq_version: AtomicU64,
    /// The device is gone and its stream will never play again.
    lost: AtomicBool,
}

enum Command {
    Play {
        track: EntryId,
        path: PathBuf,
        position: Duration,
        request: u64,
    },
    Stop,
    Quit,
}

pub struct Engine {
    stream: cpal::Stream,
    /// The device it plays on, for good: another one takes another engine.
    device: String,
    commands: Sender<Command>,
    shared: Arc<Shared>,
    timeline: Arc<Mutex<Timeline>>,
    eq: Arc<Mutex<EqSettings>>,
    out: OutFormat,
    state: PlayState,
    visual: Consumer<f32>,
    /// Last status, kept for the stopped state.
    last_track: Option<(EntryId, PathBuf, TrackInfo)>,
    /// Paused without a connection; `resume` makes a new one.
    hung_up: bool,
    /// Number of the last `Command::Play`.
    request: u64,
    decoder_thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Opens `device`, or the Windows default when none was ever chosen.
    /// `wake` is called (on any thread) when the device disappears.
    pub fn new(
        device: Option<&DeviceChoice>,
        hooks: Hooks,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        ffmpeg_next::init().map_err(|e| format!("FFmpeg: {e}"))?;
        ffmpeg_next::util::log::set_level(ffmpeg_next::util::log::Level::Fatal);

        let device = devices::find(device.map(|d| d.id.as_str())).ok_or_else(|| match device {
            Some(d) => lang::device_missing(&d.name),
            None => lang::t().no_output.to_owned(),
        })?;
        let device_id = device.id().map_err(|e| e.to_string())?.to_string();
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            let format = format!("{:?}", config.sample_format());
            return Err(lang::unsupported_samples(&format));
        }
        let config: cpal::StreamConfig = config.into();
        let out = OutFormat {
            rate: config.sample_rate,
            channels: config.channels,
        };
        let capacity =
            (out.rate as usize * usize::from(out.channels) * BUFFER.as_millis() as usize) / 1000;

        let shared = Arc::new(Shared {
            gain: AtomicU32::new(1.0f32.to_bits()),
            session: AtomicU64::new(0),
            played: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            session_done: AtomicBool::new(true),
            visual_on: AtomicBool::new(false),
            eq_version: AtomicU64::new(0),
            lost: AtomicBool::new(false),
        });
        let eq = Arc::new(Mutex::new(EqSettings::default()));
        let (visual_tx, visual_rx) = RingBuffer::<f32>::new(VISUAL_CAPACITY);
        let (handoff_tx, handoff_rx) = RingBuffer::<(u64, Consumer<f32>)>::new(4);
        let (garbage_tx, garbage_rx) = RingBuffer::<Consumer<f32>>::new(16);
        let (_, idle) = RingBuffer::<f32>::new(1);

        let stream = device
            .build_output_stream::<f32, _, _>(
                config,
                output_callback(
                    idle,
                    handoff_rx,
                    garbage_tx,
                    visual_tx,
                    shared.clone(),
                    out.channels,
                ),
                {
                    let shared = shared.clone();
                    move |e: cpal::Error| {
                        log::line(&format!("audio stream: {e}"));
                        // The rest (e.g. no real-time priority) does not
                        // stop the music.
                        if matches!(
                            e.kind(),
                            ErrorKind::DeviceNotAvailable
                                | ErrorKind::StreamInvalidated
                                | ErrorKind::BackendError
                        ) {
                            shared.lost.store(true, Ordering::Relaxed);
                            wake();
                        }
                    }
                },
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.pause().map_err(|e| e.to_string())?;

        let timeline = Arc::new(Mutex::new(Timeline::default()));
        let (commands, command_rx) = mpsc::channel();
        let decoder_thread = {
            let timeline = timeline.clone();
            let shared = shared.clone();
            let eq = eq.clone();
            thread::Builder::new()
                .name("lama-decoder".into())
                .spawn(move || {
                    DecoderThread {
                        commands: command_rx,
                        handoff: handoff_tx,
                        garbage: garbage_rx,
                        timeline,
                        shared,
                        hooks,
                        out,
                        capacity,
                        session: 0,
                        request: 0,
                        eq,
                        eq_seen: u64::MAX,
                        eq_processor: EqProcessor::new(out.rate, out.channels),
                    }
                    .run()
                })
                .map_err(|e| e.to_string())?
        };

        Ok(Self {
            stream,
            device: device_id,
            commands,
            shared,
            timeline,
            eq,
            out,
            state: PlayState::Stopped,
            visual: visual_rx,
            last_track: None,
            hung_up: false,
            request: 0,
            decoder_thread: Some(decoder_thread),
        })
    }

    pub fn out_format(&self) -> OutFormat {
        self.out
    }

    /// Id of the device it plays on.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The device has disappeared: this engine is of no more use.
    pub fn lost(&self) -> bool {
        self.shared.lost.load(Ordering::Relaxed)
    }

    /// Goes on where an engine on another device was.
    pub fn take_over(&mut self, from: &Status) {
        let (Some(track), Some(path)) = (from.track, from.path.as_deref()) else {
            return;
        };
        if from.state == PlayState::Stopped {
            return;
        }
        if let Some(info) = &from.info {
            // Shown until the new sound starts.
            self.timeline.lock().unwrap().segments = vec![Segment {
                start_frame: 0,
                track,
                path: path.to_path_buf(),
                offset: from.position,
                info: info.clone(),
            }];
        }
        if from.state == PlayState::Playing {
            self.play(track, path, from.position);
        } else if is_address(path) {
            self.hung_up = true;
            self.state = PlayState::Paused;
        } else {
            self.seek_paused(track, path, from.position);
            self.state = PlayState::Paused;
        }
    }

    /// Plays queue entry `track` from `position`. Internet radio is always
    /// live: there the position is only what the listening time goes on from.
    pub fn play(&mut self, track: EntryId, path: &Path, position: Duration) {
        self.send_play(track, path, position);
        self.state = PlayState::Playing;
        self.start_stream();
    }

    fn send_play(&mut self, track: EntryId, path: &Path, position: Duration) {
        self.hung_up = false;
        self.request += 1;
        let _ = self.commands.send(Command::Play {
            track,
            path: path.to_path_buf(),
            position,
            request: self.request,
        });
    }

    fn start_stream(&self) {
        if self.stream.play().is_err() {
            self.shared.lost.store(true, Ordering::Relaxed);
        }
    }

    /// Moves to `position` of `track` without starting the sound: used for
    /// seeking while paused. The new audio is decoded into the buffer and
    /// waits there for `resume`.
    pub fn seek_paused(&mut self, track: EntryId, path: &Path, position: Duration) {
        self.send_play(track, path, position);
    }

    pub fn pause(&mut self) {
        if self.state == PlayState::Playing {
            let _ = self.stream.pause();
            let status = self.status();
            if self.state != PlayState::Playing {
                return; // it had just ended
            }
            // A station does not wait, so nothing is kept for later.
            if status.live() || status.connecting {
                let _ = self.commands.send(Command::Stop);
                self.hung_up = true;
            }
            self.state = PlayState::Paused;
        }
    }

    pub fn resume(&mut self) {
        if self.state == PlayState::Paused {
            if self.hung_up {
                let status = self.status();
                if let (Some(track), Some(path)) = (status.track, status.path) {
                    self.play(track, &path, status.position);
                }
                return;
            }
            self.start_stream();
            self.state = PlayState::Playing;
        }
    }

    pub fn stop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        let _ = self.stream.pause();
        self.hung_up = false;
        self.state = PlayState::Stopped;
    }

    /// Volume 0..=1 (slider position, logarithmic curve).
    pub fn set_volume(&self, volume: f32) {
        self.shared
            .gain
            .store(volume_to_gain(volume).to_bits(), Ordering::Relaxed);
    }

    /// New equalizer settings; heard after the buffer's delay (~100 ms).
    pub fn set_eq(&self, settings: &EqSettings) {
        *self.eq.lock().unwrap() = settings.clone();
        self.shared.eq_version.fetch_add(1, Ordering::Relaxed);
    }

    /// Turns the hand-over of samples to the visualizer on or off (off: the
    /// output callback does no extra work at all).
    pub fn set_visual(&self, on: bool) {
        self.shared.visual_on.store(on, Ordering::Relaxed);
    }

    /// Moves the samples played since the last call (mono, before the
    /// volume) into `out`.
    pub fn take_visual(&mut self, out: &mut Vec<f32>) {
        let n = self.visual.slots();
        if let Ok(chunk) = self.visual.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            chunk.commit_all();
        }
    }

    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Queue entries found unplayable since the last call.
    pub fn take_failed(&self) -> Vec<EntryId> {
        std::mem::take(&mut self.timeline.lock().unwrap().failed)
    }

    /// Addresses that did not play since the last call. Playback stops at
    /// one, unless it only came up in the course of the queue.
    pub fn take_unreachable(&self) -> Vec<(EntryId, Problem)> {
        std::mem::take(&mut self.timeline.lock().unwrap().unreachable)
    }

    /// The current status. Also notices the end of playback.
    pub fn status(&mut self) -> Status {
        let t = self.timeline.lock().unwrap();
        let heard_session = self.shared.session.load(Ordering::Relaxed);
        let played = self.shared.played.load(Ordering::Relaxed);

        let current = if heard_session == t.session {
            t.segments
                .iter()
                .rev()
                .find(|s| s.start_frame <= played)
                .map(|s| (s, played - s.start_frame))
        } else {
            // The callback has not switched to the new session yet.
            t.segments.first().map(|s| (s, 0))
        };
        let finished = self.state == PlayState::Playing
            && heard_session == t.session
            // Not the end of what played before the last `play`.
            && t.request == self.request
            && t.done
            && played >= t.written;
        let mut status = Status {
            state: self.state,
            track: None,
            path: None,
            position: Duration::ZERO,
            info: None,
            connecting: false,
        };
        if let Some((seg, frames)) = current {
            // Whatever is still in the buffer is heard first.
            status.connecting = t.waiting
                && !self.hung_up
                && self.state != PlayState::Stopped
                && (heard_session != t.session || played >= t.written);
            status.track = Some(seg.track);
            status.path = Some(seg.path.clone());
            status.info = Some(seg.info.clone());
            status.position =
                seg.offset + Duration::from_secs_f64(frames as f64 / f64::from(self.out.rate));
            self.last_track = Some((seg.track, seg.path.clone(), seg.info.clone()));
        }
        drop(t);

        if finished {
            let _ = self.stream.pause();
            self.state = PlayState::Stopped;
        }
        if self.state == PlayState::Stopped {
            status.state = PlayState::Stopped;
            status.position = Duration::ZERO;
            if let Some((track, path, info)) = &self.last_track {
                status.track = Some(*track);
                status.path = Some(path.clone());
                status.info = Some(info.clone());
            }
        }
        status
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.stream.pause();
        let _ = self.commands.send(Command::Quit);
        if let Some(t) = self.decoder_thread.take() {
            let _ = t.join();
        }
    }
}

/// The real-time part. Everything it touches was allocated beforehand.
fn output_callback(
    mut consumer: Consumer<f32>,
    mut handoff: Consumer<(u64, Consumer<f32>)>,
    mut garbage: Producer<Consumer<f32>>,
    mut visual: Producer<f32>,
    shared: Arc<Shared>,
    channels: u16,
) -> impl FnMut(&mut [f32], &cpal::OutputCallbackInfo) + Send + 'static {
    let channels = usize::from(channels);
    move |data, _| {
        while let Ok((session, fresh)) = handoff.pop() {
            let old = std::mem::replace(&mut consumer, fresh);
            if let Err(rtrb::PushError::Full(old)) = garbage.push(old) {
                // Freeing here would mean deallocating in the audio thread;
                // leaking one small ring buffer is the lesser evil.
                std::mem::forget(old);
            }
            shared.session.store(session, Ordering::Relaxed);
            shared.played.store(0, Ordering::Relaxed);
        }

        let take = data.len().min(consumer.slots());
        if take > 0
            && let Ok(chunk) = consumer.read_chunk(take)
        {
            let (a, b) = chunk.as_slices();
            data[..a.len()].copy_from_slice(a);
            data[a.len()..take].copy_from_slice(b);
            chunk.commit_all();
        }
        // For the visualizer: mono, before the volume, only what fits (when
        // nobody reads, samples are simply not handed over).
        if shared.visual_on.load(Ordering::Relaxed) {
            let frames = (take / channels).min(visual.slots());
            if frames > 0
                && let Ok(mut chunk) = visual.write_chunk(frames)
            {
                let (a, b) = chunk.as_mut_slices();
                let mono = |f: usize| {
                    data[f * channels..(f + 1) * channels].iter().sum::<f32>() / channels as f32
                };
                for (k, s) in a.iter_mut().enumerate() {
                    *s = mono(k);
                }
                let off = a.len();
                for (k, s) in b.iter_mut().enumerate() {
                    *s = mono(off + k);
                }
                chunk.commit_all();
            }
        }

        let gain = f32::from_bits(shared.gain.load(Ordering::Relaxed));
        for s in &mut data[..take] {
            *s *= gain;
        }
        data[take..].fill(0.0);

        let played = shared
            .played
            .fetch_add((take / channels) as u64, Ordering::Relaxed);
        if take < data.len() && played > 0 && !shared.session_done.load(Ordering::Relaxed) {
            shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct DecoderThread {
    commands: Receiver<Command>,
    handoff: Producer<(u64, Consumer<f32>)>,
    garbage: Consumer<Consumer<f32>>,
    timeline: Arc<Mutex<Timeline>>,
    shared: Arc<Shared>,
    hooks: Hooks,
    out: OutFormat,
    capacity: usize,
    session: u64,
    /// The `Command::Play` being carried out.
    request: u64,
    eq: Arc<Mutex<EqSettings>>,
    /// Equalizer version last applied.
    eq_seen: u64,
    eq_processor: EqProcessor,
}

/// Why decoding a session stopped early.
enum Interrupt {
    Command(Command),
    Disconnected,
}

impl DecoderThread {
    fn run(mut self) {
        let mut pending: Option<Command> = None;
        loop {
            self.free_garbage();
            let command = match pending.take() {
                Some(c) => c,
                None => match self.commands.recv_timeout(Duration::from_millis(500)) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            match command {
                Command::Quit => return,
                // Decoding of the old session was interrupted; the device
                // stream is paused by the engine, and the next Play hands the
                // callback a fresh buffer before it reads anything.
                Command::Stop => self.finish_session(),
                Command::Play {
                    track,
                    path,
                    position,
                    request,
                } => {
                    self.request = request;
                    match self.play(track, path, position) {
                        Ok(()) => {}
                        Err(Interrupt::Command(c)) => pending = Some(c),
                        Err(Interrupt::Disconnected) => return,
                    }
                }
            }
        }
    }

    /// Starts a session: a fresh ring buffer, handed to the callback.
    fn new_session(&mut self) -> Producer<f32> {
        self.session += 1;
        let (producer, consumer) = RingBuffer::new(self.capacity);
        let mut item = (self.session, consumer);
        // The callback empties the hand-off queue every few milliseconds
        // while the stream runs. If it does not (device gone), give up after
        // a second rather than hang the decoder thread.
        for _ in 0..500 {
            match self.handoff.push(item) {
                Ok(()) => break,
                Err(rtrb::PushError::Full(back)) => {
                    item = back;
                    self.free_garbage();
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
        let mut t = self.timeline.lock().unwrap();
        let failed = std::mem::take(&mut t.failed);
        let unreachable = std::mem::take(&mut t.unreachable);
        *t = Timeline {
            session: self.session,
            request: self.request,
            failed,
            unreachable,
            ..Timeline::default()
        };
        drop(t);
        self.shared.session_done.store(false, Ordering::Relaxed);
        producer
    }

    /// Picks up equalizer changes (one atomic read when nothing changed).
    fn refresh_eq(&mut self) {
        let v = self.shared.eq_version.load(Ordering::Relaxed);
        if v != self.eq_seen {
            self.eq_seen = v;
            let settings = self.eq.lock().unwrap().clone();
            self.eq_processor.configure(&settings);
        }
    }

    fn finish_session(&mut self) {
        let mut t = self.timeline.lock().unwrap();
        t.done = true;
        t.waiting = false;
        drop(t);
        self.shared.session_done.store(true, Ordering::Relaxed);
    }

    fn free_garbage(&mut self) {
        while let Ok(old) = self.garbage.pop() {
            drop(old);
        }
    }

    fn poll_command(&self) -> Result<(), Interrupt> {
        match self.commands.try_recv() {
            Ok(c) => Err(Interrupt::Command(c)),
            Err(mpsc::TryRecvError::Empty) => Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err(Interrupt::Disconnected),
        }
    }

    /// Plays from `track` on, then whatever the queue says comes next,
    /// all into one session (gapless), until the queue ends or a command
    /// interrupts.
    fn play(&mut self, track: EntryId, path: PathBuf, position: Duration) -> Result<(), Interrupt> {
        let mut out = SessionOut {
            producer: self.new_session(),
            written: 0,
            buf: Vec::with_capacity(32 * 1024),
        };
        // A jump: the filters must not ring on from the old audio.
        self.eq_processor.reset();
        let mut failed_in_a_row = 0usize;
        let mut current = Some((track, path, position));
        let mut asked_for = true;

        while let Some((index, path, start)) = current.take() {
            self.poll_command()?;
            let web = is_address(&path);
            let local = web.then(|| (self.hooks.local)(&path)).flatten();
            let played = if web && local.is_none() {
                let ended = self.play_address(index, &path, start, &mut out)?;
                self.wait_for_network(false);
                match ended {
                    Ok(()) => true,
                    Err(problem) => {
                        let mut t = self.timeline.lock().unwrap();
                        t.unreachable.push((index, problem));
                        // Whoever listens to a station does not want some
                        // other music all of a sudden.
                        if asked_for || problem == Problem::Lost {
                            break;
                        }
                        false
                    }
                }
            } else {
                let file = local.as_deref().unwrap_or(&path);
                self.play_file(index, &path, file, start, &mut out)?
            };
            asked_for = false;
            if played {
                failed_in_a_row = 0;
            } else {
                failed_in_a_row += 1;
                // Everything unplayable (e.g. a vanished drive): stop
                // instead of spinning through the queue forever.
                if failed_in_a_row > 64 {
                    break;
                }
            }
            current = (self.hooks.next)(index).map(|(i, p)| (i, p, Duration::ZERO));
        }
        self.finish_session();
        Ok(())
    }

    /// `path` is what the queue has, `file` what is read. Returns whether
    /// there was anything to play.
    fn play_file(
        &mut self,
        track: EntryId,
        path: &Path,
        file: &Path,
        start: Duration,
        out: &mut SessionOut,
    ) -> Result<bool, Interrupt> {
        let opened = Decoder::open(file, self.out).and_then(|mut d| {
            d.seek(start)?;
            Ok(d)
        });
        let mut decoder = match opened {
            Ok(d) => d,
            Err(e) => {
                log::line(&format!("cannot play {}: {e}", file.display()));
                self.timeline.lock().unwrap().failed.push(track);
                return Ok(false);
            }
        };
        let mut info = decoder.info().clone();
        if file != path && info.title.is_none() {
            // An address would be shown otherwise.
            info.title = file.file_stem().map(|s| s.to_string_lossy().into_owned());
        }
        self.timeline.lock().unwrap().segments.push(Segment {
            start_frame: out.written,
            track,
            path: path.to_path_buf(),
            offset: start,
            info,
        });
        loop {
            self.poll_command()?;
            out.buf.clear();
            let more = decoder.decode_more(&mut out.buf);
            self.write(out)?;
            match more {
                Ok(true) => {}
                Ok(false) => return Ok(true),
                Err(e) => {
                    log::line(&format!("{} breaks off: {e}", file.display()));
                    return Ok(true);
                }
            }
        }
    }

    /// The same for a network address.
    fn play_address(
        &mut self,
        track: EntryId,
        path: &Path,
        start: Duration,
        out: &mut SessionOut,
    ) -> Result<Result<(), Problem>, Interrupt> {
        let mut remote = Remote::open(&path.to_string_lossy(), start, self.out);
        let first_frame = out.written;
        self.timeline.lock().unwrap().segments.push(Segment {
            start_frame: first_frame,
            track,
            path: path.to_path_buf(),
            offset: start,
            info: TrackInfo::default(),
        });
        self.wait_for_network(true);
        loop {
            self.poll_command()?;
            out.buf.clear();
            match remote.next(&mut out.buf) {
                Step::Audio => {
                    self.wait_for_network(false);
                    self.write(out)?;
                }
                Step::Info(info) => {
                    let frames = out.written - first_frame;
                    let offset =
                        start + Duration::from_secs_f64(frames as f64 / f64::from(self.out.rate));
                    let played = self.shared.played.load(Ordering::Relaxed);
                    let heard = self.shared.session.load(Ordering::Relaxed) == self.session;
                    let mut t = self.timeline.lock().unwrap();
                    let segment = Segment {
                        start_frame: out.written,
                        track,
                        path: path.to_path_buf(),
                        offset,
                        info,
                    };
                    match t.segments.last_mut() {
                        Some(last) if last.start_frame == out.written => *last = segment,
                        _ => t.segments.push(segment),
                    }
                    // A station may play for days: songs long gone are not
                    // needed, only the one heard now and those to come.
                    if heard {
                        let now = t.segments.iter().rposition(|s| s.start_frame <= played);
                        t.segments.drain(..now.unwrap_or(0));
                    }
                }
                Step::Wait => self.wait_for_network(true),
                Step::End => return Ok(Ok(())),
                Step::Failed(problem) => return Ok(Err(problem)),
            }
        }
    }

    fn wait_for_network(&mut self, wait: bool) {
        // Told apart from a decoder that is too slow.
        if self.shared.session_done.swap(wait, Ordering::Relaxed) != wait {
            self.timeline.lock().unwrap().waiting = wait;
        }
    }

    /// Equalizes what is in `out.buf` and puts it into the ring buffer.
    fn write(&mut self, out: &mut SessionOut) -> Result<(), Interrupt> {
        self.refresh_eq();
        self.eq_processor.process(&mut out.buf);
        let mut samples = &out.buf[..];
        while !samples.is_empty() {
            let n = samples.len().min(out.producer.slots());
            if n == 0 {
                self.free_garbage();
                thread::sleep(Duration::from_millis(5));
                self.poll_command()?;
                continue;
            }
            let mut chunk = out.producer.write_chunk(n).expect("slots checked");
            let (a, b) = chunk.as_mut_slices();
            a.copy_from_slice(&samples[..a.len()]);
            b.copy_from_slice(&samples[a.len()..n]);
            chunk.commit_all();
            samples = &samples[n..];
        }
        out.written += (out.buf.len() / usize::from(self.out.channels)) as u64;
        self.timeline.lock().unwrap().written = out.written;
        Ok(())
    }
}

/// Where a session's audio goes.
struct SessionOut {
    producer: Producer<f32>,
    /// Frames so far.
    written: u64,
    /// Decoded, not yet written (reused).
    buf: Vec<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve_is_logarithmic() {
        assert_eq!(volume_to_gain(0.0), 0.0);
        assert_eq!(volume_to_gain(1.0), 1.0);
        // Half the slider is -25 dB.
        let half = volume_to_gain(0.5);
        assert!((20.0 * half.log10() + 25.0).abs() < 0.01);
        // Monotonic.
        let mut last = 0.0;
        for i in 1..=100 {
            let g = volume_to_gain(i as f32 / 100.0);
            assert!(g > last);
            last = g;
        }
    }
}
