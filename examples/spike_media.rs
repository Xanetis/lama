// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Spike 3: Windows media overlay (System Media Transport Controls) and
//! media keys through `souvlaki`.
//!
//! What it checks (see NOTES.md, "Test 3"):
//! - the overlay shows title, artist, album and cover of the current track,
//! - play/pause/next/previous/stop from the overlay and from media keys reach
//!   the app, also while it is minimized,
//! - a track without an artist shows an empty artist, never "unknown".
//!
//! Playback is simulated (a clock, no audio). Throwaway code.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use lama::win32;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

const TITLE: &str = "Lama (test nakładki)";
const GREEN: Color32 = Color32::from_rgb(0x00, 0xE0, 0x00);
const SEEK_STEP: Duration = Duration::from_secs(5);
/// Winamp rule: "previous" within this time goes to the previous track,
/// later it restarts the current one.
const PREV_RESTART_AFTER: Duration = Duration::from_secs(5);

/// Media keys seen in the raw Windows message queue of our windows
/// (diagnostics: do the keys reach the app at all, outside the overlay?).
static RAW_KEYS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Thread message hook (WH_GETMESSAGE): sees every message our UI thread
/// takes from its queue, before winit handles it. Never swallows anything.
unsafe extern "system" fn raw_message_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, MSG, WM_APPCOMMAND, WM_KEYDOWN, WM_SYSKEYDOWN,
    };
    if code >= 0 {
        // SAFETY: for WH_GETMESSAGE with code >= 0, lparam points to a MSG.
        let msg = unsafe { &*(lparam as *const MSG) };
        let name = |vk: usize| match vk {
            0xB0 => Some("NEXT"),
            0xB1 => Some("PREV"),
            0xB2 => Some("STOP"),
            0xB3 => Some("PLAY/PAUSE"),
            _ => None,
        };
        let seen = match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                name(msg.wParam).map(|n| format!("KLAWISZ {n} (WM_KEYDOWN)"))
            }
            WM_APPCOMMAND => Some(format!("KLAWISZ WM_APPCOMMAND lParam={:#x}", msg.lParam)),
            _ => None,
        };
        if let Some(text) = seen
            && let Ok(mut keys) = RAW_KEYS.lock()
        {
            keys.push(text);
        }
    }
    // SAFETY: passing the hook chain on, as required.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn install_raw_message_hook() {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_GETMESSAGE};
    // SAFETY: thread-local hook on our own (UI) thread, no module handle needed.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(raw_message_hook),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
    if hook.is_null() {
        RAW_KEYS
            .lock()
            .unwrap()
            .push("BŁĄD: hak komunikatów nie wstał".to_owned());
    }
}

struct Track {
    title: &'static str,
    artist: Option<&'static str>,
    album: &'static str,
    length: Duration,
}

const TRACKS: [Track; 3] = [
    Track {
        title: "Gdzie jest lama?",
        artist: Some("Xan & Claude"),
        album: "Lama: testy",
        length: Duration::from_secs(192),
    },
    Track {
        title: "Grafit i zieleń",
        artist: Some("Xan & Claude"),
        album: "Lama: testy",
        length: Duration::from_secs(241),
    },
    Track {
        // Like a WAV from Suno: no tags at all.
        title: "utwor_bez_tagow",
        artist: None,
        album: "",
        length: Duration::from_secs(95),
    },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Stopped,
    Playing,
    Paused,
}

struct SpikeApp {
    controls: Option<MediaControls>,
    events: Option<Receiver<MediaControlEvent>>,
    log: Vec<String>,
    started: Instant,

    track: usize,
    state: State,
    /// Position at the moment `since` was taken.
    base: Duration,
    since: Instant,
    cover_url: String,
    metadata_dirty: bool,
}

impl SpikeApp {
    fn new() -> Self {
        let cover = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/assets/cover_test.png"
        );
        Self {
            controls: None,
            events: None,
            log: Vec::new(),
            started: Instant::now(),
            track: 0,
            state: State::Stopped,
            base: Duration::ZERO,
            since: Instant::now(),
            cover_url: format!("file://{}", cover.replace('/', "\\")),
            metadata_dirty: true,
        }
    }

    fn position(&self) -> Duration {
        let pos = match self.state {
            State::Playing => self.base + self.since.elapsed(),
            _ => self.base,
        };
        pos.min(TRACKS[self.track].length)
    }

    fn seek_to(&mut self, pos: Duration) {
        self.base = pos.min(TRACKS[self.track].length);
        self.since = Instant::now();
    }

    fn set_state(&mut self, state: State) {
        let pos = self.position();
        self.state = state;
        self.seek_to(if state == State::Stopped {
            Duration::ZERO
        } else {
            pos
        });
    }

    fn change_track(&mut self, track: usize) {
        self.track = track;
        self.seek_to(Duration::ZERO);
        self.metadata_dirty = true;
    }

    fn next(&mut self) {
        self.change_track((self.track + 1) % TRACKS.len());
    }

    fn previous(&mut self) {
        if self.position() > PREV_RESTART_AFTER {
            self.seek_to(Duration::ZERO);
        } else {
            // Repeat-all behaviour: wrap around to the last track.
            self.change_track((self.track + TRACKS.len() - 1) % TRACKS.len());
        }
    }

    fn log(&mut self, text: String) {
        let t = self.started.elapsed().as_secs_f32();
        self.log.insert(0, format!("{t:7.1} s  {text}"));
        self.log.truncate(14);
    }

    /// Creates the media controls once the native window exists.
    fn ensure_controls(&mut self, ctx: &egui::Context) {
        if self.controls.is_some() {
            return;
        }
        let Some(hwnd) = win32::find_thread_window(TITLE) else {
            return;
        };
        let config = PlatformConfig {
            display_name: "Lama",
            dbus_name: "lama",
            hwnd: Some(hwnd.as_ptr()),
        };
        let mut controls = match MediaControls::new(config) {
            Ok(c) => c,
            Err(e) => {
                self.log(format!("BŁĄD MediaControls::new: {e:?}"));
                return;
            }
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        // Called on a system thread: forward and wake the UI thread, which
        // handles events in `logic` (that also runs while minimized).
        let attached = controls.attach(move |event| {
            let _ = tx.send(event);
            ctx.request_repaint();
        });
        if let Err(e) = attached {
            self.log(format!("BŁĄD attach: {e:?}"));
            return;
        }
        self.controls = Some(controls);
        self.events = Some(rx);
        self.metadata_dirty = true;
        self.log("nakładka podłączona".to_owned());
    }

    fn handle(&mut self, event: MediaControlEvent, ctx: &egui::Context) {
        self.log(format!("{event:?}"));
        match event {
            MediaControlEvent::Play => self.set_state(State::Playing),
            MediaControlEvent::Pause => self.set_state(State::Paused),
            MediaControlEvent::Toggle => {
                let next = if self.state == State::Playing {
                    State::Paused
                } else {
                    State::Playing
                };
                self.set_state(next);
            }
            MediaControlEvent::Stop => self.set_state(State::Stopped),
            MediaControlEvent::Next => self.next(),
            MediaControlEvent::Previous => self.previous(),
            MediaControlEvent::Seek(dir) => self.seek_by(dir, SEEK_STEP),
            MediaControlEvent::SeekBy(dir, d) => self.seek_by(dir, d),
            MediaControlEvent::SetPosition(MediaPosition(p)) => self.seek_to(p),
            MediaControlEvent::Raise => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            MediaControlEvent::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            // Volume, shuffle, open URI and future variants: not used.
            _ => {}
        }
    }

    /// Keyboard shortcuts inside the app's windows (SPEC §8).
    fn shortcuts(&mut self, ctx: &egui::Context) -> bool {
        use egui::Key;
        let pressed = ctx.input(|i| {
            [
                Key::Z,
                Key::X,
                Key::C,
                Key::V,
                Key::B,
                Key::Space,
                Key::ArrowLeft,
                Key::ArrowRight,
            ]
            .map(|k| (k, i.key_pressed(k)))
        });
        let mut any = false;
        for (key, down) in pressed {
            if !down {
                continue;
            }
            any = true;
            self.log(format!("skrót {}", key.name()));
            match key {
                Key::Z => self.previous(),
                // Winamp: Play while playing restarts the track.
                Key::X if self.state == State::Playing => self.seek_to(Duration::ZERO),
                Key::X => self.set_state(State::Playing),
                // Pause toggles pause; it does nothing when stopped.
                Key::C | Key::Space => match self.state {
                    State::Playing => self.set_state(State::Paused),
                    State::Paused => self.set_state(State::Playing),
                    State::Stopped if key == Key::Space => self.set_state(State::Playing),
                    State::Stopped => {}
                },
                Key::V => self.set_state(State::Stopped),
                Key::B => self.next(),
                Key::ArrowLeft => self.seek_by(SeekDirection::Backward, SEEK_STEP),
                Key::ArrowRight => self.seek_by(SeekDirection::Forward, SEEK_STEP),
                _ => {}
            }
        }
        any
    }

    fn seek_by(&mut self, dir: SeekDirection, d: Duration) {
        let pos = self.position();
        let new = match dir {
            SeekDirection::Forward => pos + d,
            SeekDirection::Backward => pos.saturating_sub(d),
        };
        self.seek_to(new);
    }

    /// Pushes the current track and state to the overlay.
    fn sync(&mut self) {
        let progress = Some(MediaPosition(self.position()));
        let playback = match self.state {
            State::Stopped => MediaPlayback::Stopped,
            State::Playing => MediaPlayback::Playing { progress },
            State::Paused => MediaPlayback::Paused { progress },
        };
        let t = &TRACKS[self.track];
        let Some(controls) = self.controls.as_mut() else {
            return;
        };
        let mut errors = Vec::new();
        if self.metadata_dirty {
            let meta = MediaMetadata {
                title: Some(t.title),
                artist: Some(t.artist.unwrap_or("")),
                album: Some(t.album),
                cover_url: Some(&self.cover_url),
                duration: Some(t.length),
            };
            if let Err(e) = controls.set_metadata(meta) {
                errors.push(format!("BŁĄD set_metadata: {e:?}"));
            }
            self.metadata_dirty = false;
        }
        if let Err(e) = controls.set_playback(playback) {
            errors.push(format!("BŁĄD set_playback: {e:?}"));
        }
        for e in errors {
            self.log(e);
        }
    }
}

fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

impl eframe::App for SpikeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ensure_controls(ctx);
        let raw: Vec<String> = RAW_KEYS.lock().unwrap().drain(..).collect();
        for text in raw {
            self.log(text);
        }

        let events: Vec<_> = self
            .events
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        let changed = !events.is_empty();
        for event in events {
            self.handle(event, ctx);
        }

        // End of track: move on. Wake up exactly then, even when minimized.
        let mut advanced = false;
        if self.state == State::Playing {
            let left = TRACKS[self.track].length.saturating_sub(self.position());
            if left.is_zero() {
                self.next();
                self.log("koniec utworu → następny".to_owned());
                advanced = true;
            } else {
                ctx.request_repaint_after(left);
            }
        }
        if changed || advanced || self.metadata_dirty {
            self.sync();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut action: Option<MediaControlEvent> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            let t = &TRACKS[self.track];
            ui.label(
                RichText::new(format!("{}. {}", self.track + 1, t.title))
                    .color(GREEN)
                    .size(16.0),
            );
            ui.label(format!(
                "wykonawca: „{}”   album: „{}”",
                t.artist.unwrap_or(""),
                t.album
            ));
            ui.label(format!(
                "{:?}   {} / {}",
                self.state,
                mmss(self.position()),
                mmss(t.length)
            ));
            ui.horizontal(|ui| {
                for (label, event) in [
                    ("|<", MediaControlEvent::Previous),
                    (">", MediaControlEvent::Play),
                    ("||", MediaControlEvent::Pause),
                    ("[]", MediaControlEvent::Stop),
                    (">|", MediaControlEvent::Next),
                ] {
                    if ui.button(label).clicked() {
                        action = Some(event);
                    }
                }
            });
            ui.separator();
            let status = if self.controls.is_some() {
                "nakładka: podłączona"
            } else {
                "nakładka: brak"
            };
            ui.label(status);
            ui.label("Zdarzenia (najnowsze na górze):");
            for line in &self.log {
                ui.label(RichText::new(line).monospace().small());
            }
        });
        if let Some(event) = action {
            self.handle(event, ui.ctx());
            self.sync();
        }
        if self.shortcuts(ui.ctx()) {
            self.sync();
        }
        // The clock on screen ticks once a second while playing.
        if self.state == State::Playing {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }
}

fn main() -> eframe::Result {
    // eframe runs its event loop on this thread, so the hook sees its messages.
    install_raw_message_hook();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([460.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
            Ok(Box::new(SpikeApp::new()))
        }),
    )
}
