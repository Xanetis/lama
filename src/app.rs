// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The application: shared state, user actions and the window contents.
//!
//! The player window (the root viewport) owns the audio engine and the media
//! overlay. The other windows run their own passes; they read the shared
//! state and push `Action`s, which the player window carries out.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Vec2,
    ViewportCommand, ViewportId, pos2, vec2,
};
use eframe::{egui_wgpu, wgpu};

use crate::audio::devices::{self, DeviceChoice, OutputDevice};
use crate::audio::eq::{self, EqSettings, Preset};
use crate::audio::{Engine, Hooks, LocalFile, NextTrack, PlayState, Status, is_address, suno};
use crate::backup::{self, Backup};
use crate::diag;
use crate::drop_target;
use crate::lang::{self, Lang};
use crate::library::{self, Library, LibraryConfig};
use crate::log;
use crate::media::{Media, MediaControlEvent, SeekDirection};
use crate::persist::{self, SavedState};
use crate::playlist;
use crate::presence::{self, News, Presence};
use crate::queue::{Entry, EntryId, Previous, Queue, Repeat};
use crate::stations::{self, Station};
use crate::tags::{self, TagReader};
use crate::ui::about;
use crate::ui::chrome::{self, LayoutRef, Win};
use crate::ui::icons::{self, Face, Icon};
use crate::ui::library_view::{self, LibraryUi};
use crate::ui::menu;
use crate::ui::playlists;
use crate::ui::theme::{self, CURRENT, ERROR, GREEN, PANEL, SELECTION, UNAVAILABLE};
use crate::ui::visualizer::{VisMode, Visualizer};
use crate::win32;

/// Changes are written this long after the last one (SPEC section 7).
const SAVE_DELAY: Duration = Duration::from_secs(1);
/// While playing, the position is also saved this often, so a crash or a
/// power cut loses at most this much (decision 25: a rare wake-up for a
/// small file is fine, "zero timers" is about repainting).
const POSITION_SAVE_EVERY: Duration = Duration::from_secs(10);

/// Arrow keys seek by this much (SPEC section 8).
const SEEK_STEP: Duration = Duration::from_secs(5);

/// Everything the user can ask for, from any window or the media overlay.
#[derive(Clone, Debug)]
pub enum Action {
    /// Play queue entry at this position.
    Play(usize),
    /// Winamp "Play": restart when playing, otherwise play.
    PlayButton,
    /// Winamp "Pause": toggle pause (nothing when stopped).
    Pause,
    /// Space / media key: pause or play.
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekTo(Duration),
    SeekBy(Duration, bool),
    Volume(f32),
    ToggleShuffle,
    CycleRepeat,
    /// Files or folders; `play` starts the first of them.
    Add(Vec<PathBuf>, bool),
    /// Entries by id (the playlist selection).
    RemoveMany(Vec<EntryId>),
    /// The equalizer settings in `State::eq` changed.
    EqChanged,
    /// Drag and drop in the playlist: these entries, in list order, move
    /// together to insertion slot `usize` (0..=len, counted before the move).
    MoveBlock(Vec<EntryId>, usize),
    Clear,
    /// Entries from the library (tags already known).
    Insert(Vec<Entry>, Placement),
    /// Plays a station; one that is in the queue already is not added again.
    PlayStation(Entry),
    /// Network addresses for the list of stations.
    AddStations(Vec<Entry>),
    /// Folders (or drives) for the library.
    LibraryAddFolders(Vec<PathBuf>),
    /// Settings (the menu in the player's title bar).
    Scale(f32),
    Snapping(f32),
    Language(Lang),
    /// Play on this device from now on.
    Device(DeviceChoice),
    SaveBackup,
    /// Asks for the file, then whether to go on; then Lama restarts.
    RestoreBackup,
    ShowLogs,
    ShowLicenses,
    ResetLayout,
    /// Show the library window with its options.
    LibraryFolders,
    /// Look whether files of the queue have vanished.
    CheckFiles,
    /// Open, save or extend a playlist file.
    Playlist(playlists::Request),
    /// A playlist has been read: in place of the queue, or at its end.
    LoadPlaylist {
        entries: Vec<Entry>,
        file: PathBuf,
        append: bool,
    },
}

/// Where tracks from the library go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    End,
    /// Right after the current track.
    Next,
    /// At this queue position (dropped into the playlist).
    At(usize),
    /// At the end, and the first of them plays.
    EndAndPlay,
}

/// Where the playlist's rows are, in global points, so a drag from the
/// library can tell where it would land.
#[derive(Clone, Copy, Debug)]
pub struct PlaylistGeom {
    pub list: Rect,
    /// Top of row 0 (scrolled away rows included).
    pub row0: f32,
    pub row_h: f32,
    pub len: usize,
}

impl PlaylistGeom {
    /// The insertion slot (0..=len) nearest to `p` and the y of its line.
    pub fn slot(&self, p: egui::Pos2) -> Option<(usize, f32)> {
        if !self.list.contains(p) {
            return None;
        }
        let k = ((p.y - self.row0) / self.row_h)
            .round()
            .clamp(0.0, self.len as f32) as usize;
        Some((k, self.row0 + k as f32 * self.row_h))
    }
}

/// State shared by all windows.
pub struct State {
    pub queue: Queue,
    pub status: Status,
    pub volume: f32,
    /// Time display: elapsed (false) or remaining (true).
    pub show_remaining: bool,
    pub actions: Vec<Action>,
    pub error: Option<String>,
    /// Why the last network address did not play; until the next "play".
    pub unreachable: Option<String>,
    /// The playback device the user chose.
    pub device: Option<DeviceChoice>,
    /// Devices for the menu, as of its last opening.
    pub devices: Vec<OutputDevice>,
    /// To put in place of the settings once the window is closed.
    restore: Option<Backup>,
    /// After a restart: where the current track was left. "Play" resumes
    /// from here; the display shows it like a pause.
    pub resume_at: Option<Duration>,
    /// Bumped on every change to the queue that should reach the queue file.
    pub queue_version: u64,
    pub vis_mode: VisMode,
    pub eq: EqSettings,
    /// The user's own presets (the built-in ones are in `eq::built_in_presets`).
    pub eq_presets: Vec<Preset>,
    /// Preset shown in the list; cleared when a slider moves.
    pub eq_preset: Option<String>,
    /// The library thread (started with the player window).
    pub library: Option<Library>,
    pub library_config: LibraryConfig,
    pub library_ui: LibraryUi,
    /// The user's radio stations (saved).
    pub stations: Vec<Station>,
    pub playlist_geom: Option<PlaylistGeom>,
    pub playlist_sel: PlaylistSelection,
    /// Playlist files used lately, the latest first (saved).
    pub playlists: Vec<PathBuf>,
    /// The file the queue was opened from or saved to.
    pub playlist_file: Option<PathBuf>,
    /// A file dialog is open.
    pub file_dialog: bool,
    pub note: Option<playlists::Note>,
    /// "Dodaj adres…": what is typed so far.
    pub typed_address: Option<String>,
    /// Status text of the playlist, for this `queue_version`.
    queue_summary: (u64, String),
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            queue: Queue::new(),
            status: Status {
                state: PlayState::Stopped,
                track: None,
                path: None,
                position: Duration::ZERO,
                info: None,
                connecting: false,
            },
            volume: 0.8,
            show_remaining: false,
            actions: Vec::new(),
            error: None,
            unreachable: None,
            device: None,
            devices: Vec::new(),
            restore: None,
            resume_at: None,
            queue_version: 0,
            vis_mode: VisMode::Bars,
            eq: EqSettings::default(),
            eq_presets: Vec::new(),
            eq_preset: None,
            library: None,
            library_config: LibraryConfig::default(),
            library_ui: LibraryUi::default(),
            stations: Vec::new(),
            playlist_geom: None,
            playlist_sel: PlaylistSelection::default(),
            playlists: Vec::new(),
            playlist_file: None,
            file_dialog: false,
            note: None,
            typed_address: None,
            queue_summary: (u64::MAX, String::new()),
        }
    }

    /// Length of the current track; internet radio has none, whatever a
    /// playlist file says.
    pub fn duration(&self) -> Option<Duration> {
        if self.status.live() {
            return None;
        }
        let info = self.status.info.as_ref();
        info.and_then(|i| i.duration)
            .or_else(|| self.queue.current_entry().and_then(|e| e.duration))
    }

    /// Position to show and to resume from.
    pub fn position(&self) -> Duration {
        match (self.status.state, self.resume_at) {
            (PlayState::Stopped, Some(p)) => p,
            _ => self.status.position,
        }
    }
}

pub type StateRef = Arc<Mutex<State>>;

pub(crate) fn push_action(ctx: &egui::Context, state: &StateRef, action: Action) {
    state.lock().unwrap().actions.push(action);
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// What was dropped, and onto which window.
type Dropped = (Win, Vec<PathBuf>);

pub struct LamaApp {
    ctx: egui::Context,
    state: StateRef,
    layout: LayoutRef,
    /// None: no device to play on (`State::error` says why).
    engine: Option<Engine>,
    /// What a new engine asks.
    hooks: Hooks,
    media: Option<Media>,
    media_failed: bool,
    /// Files and links dropped onto the windows. A channel, because they
    /// arrive amid Windows' messages, where nothing may wait for a lock.
    drops: (Sender<Dropped>, Receiver<Dropped>),
    /// The player's window takes links too (the others: `setup_children`).
    takes_links: bool,
    tags: TagReader,
    /// Notices files of the queue that vanish and come back.
    presence: Presence,
    /// Track the overlay and the playlist were last told about.
    announced: Option<EntryId>,
    /// The same for the song on the radio.
    announced_song: Option<String>,
    /// Where `last_queue.m3u8` and `stan.json` live (none: nothing is saved).
    data_dir: Option<PathBuf>,
    saved_queue_version: u64,
    queue_dirty_since: Option<Instant>,
    /// Last saved state, position left out while playing (it changes all
    /// the time; it is saved on pause, stop, track change and exit).
    saved_state: Option<SavedState>,
    state_dirty_since: Option<Instant>,
    /// When `stan.json` was last written.
    state_written: Instant,
    visualizer: Visualizer,
    /// Samples taken from the engine for the visualizer (reused).
    visual_buf: Vec<f32>,
}

/// Runs until the window is closed. `saved` is what the last run left in
/// `data_dir`; the language is already set.
pub fn run(data_dir: Option<PathBuf>, saved: SavedState) -> eframe::Result {
    let state: StateRef = Arc::new(Mutex::new(State::new()));
    {
        let mut s = state.lock().unwrap();
        if let Some(dir) = &data_dir {
            s.queue.push(persist::load_queue(dir));
        }
        s.volume = saved.volume.clamp(0.0, 1.0);
        s.device = saved.device.clone();
        s.queue.repeat = saved.repeat;
        s.show_remaining = saved.show_remaining;
        s.eq = saved.eq.clone();
        s.eq_presets = saved.eq_presets.clone();
        s.eq_preset = saved.eq_preset.clone();
        s.library_config = saved.library.clone();
        s.playlists = saved.playlists.clone();
        s.library_ui.query.view = saved.library_view;
        s.library_ui.query.sort = saved.library_sort;
        s.library_ui.radio = saved.library_radio;
        s.stations = saved.stations.clone();
        s.vis_mode = match saved.vis_mode {
            VisMode::Off => VisMode::Bars,
            m => m,
        };
        if let Some(order) = saved.shuffle_order.clone() {
            s.queue.restore_shuffle(order);
        }
        s.queue.set_current(saved.current);
        if s.queue.current().is_some() && saved.position_secs > 0 {
            s.resume_at = Some(Duration::from_secs(saved.position_secs));
        }
    }
    // Files given on the command line (e.g. dropped onto the exe).
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if !args.is_empty() {
        state.lock().unwrap().actions.push(Action::Add(args, true));
    }

    let layout = match &saved.layout {
        Some(l) => chrome::Layout::from_saved(l),
        None => chrome::Layout::new(pos2(200.0, 150.0)),
    };
    let layout: LayoutRef = Arc::new(Mutex::new(layout));
    let mut options = eframe::NativeOptions {
        viewport: chrome::root_builder(&layout.lock().unwrap()),
        ..Default::default()
    };
    // No waiting for vsync. Windows serves the paints of the other windows
    // before the player's, and with vsync each of them took a whole screen
    // refresh: the visualizer stuttered whenever the cursor crossed them
    // (measured: up to 230 ms, now 31 ms at most). The windows are composited
    // by DWM, so nothing tears. `LAMA_PRESENT=vsync` brings vsync back.
    options.wgpu_options.surface.present_mode = match std::env::var("LAMA_PRESENT").as_deref() {
        Ok("vsync") => wgpu::PresentMode::AutoVsync,
        _ => wgpu::PresentMode::AutoNoVsync,
    };
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        // `WGPU_BACKEND=vulkan` (or opengl) for comparisons.
        setup.instance_descriptor.backends =
            wgpu::Backends::from_env().unwrap_or(wgpu::Backends::DX12);
        // The one that comes with Windows. By default wgpu takes any
        // dxcompiler.dll it finds on the PATH, and fails if that one is not
        // complete (seen with the Vulkan SDK).
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
        // A music player has no business waking a laptop's gaming card.
        setup.power_preference =
            wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::LowPower);
        // Small blocks of GPU memory. The default suits games: it reserved
        // 350 MB for four small windows.
        let describe = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..describe(adapter)
        });
    }
    diag::init();
    let (shared, dir) = (state.clone(), data_dir.clone());
    eframe::run_native(
        chrome::ROOT_TITLE,
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            chrome::init(&cc.egui_ctx, &layout.lock().unwrap());
            Ok(Box::new(LamaApp::new(
                state,
                layout,
                cc.egui_ctx.clone(),
                data_dir,
            )))
        }),
    )?;
    let restore = shared.lock().unwrap().restore.take();
    if let (Some(dir), Some(backup)) = (dir, restore) {
        restore_and_restart(&dir, backup);
    }
    Ok(())
}

/// Everything has been saved and closed: the files can be replaced.
fn restore_and_restart(dir: &Path, backup: Backup) {
    if let Err(e) = backup::restore(dir, backup) {
        log::line(&format!("cannot restore settings: {e}"));
        show_error(&lang::restore_failed(&e.to_string()));
    }
    let again = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
    if let Err(e) = again {
        log::line(&format!("cannot start again: {e}"));
    }
}

/// Blocks until the message is closed.
fn show_error(text: &str) {
    #[cfg(windows)]
    crate::win32::message(text, crate::win32::Message::Error);
    #[cfg(not(windows))]
    eprintln!("{text}");
}

impl LamaApp {
    fn new(
        state: StateRef,
        layout: LayoutRef,
        ctx: egui::Context,
        data_dir: Option<PathBuf>,
    ) -> Self {
        let presence = {
            let (state, ctx) = (state.clone(), ctx.clone());
            let queue = move |greyed_only: bool| {
                let s = state.lock().unwrap();
                let entries = s.queue.entries().iter();
                entries
                    .filter(|e| e.unavailable || !greyed_only)
                    .map(|e| presence::Item {
                        id: e.id,
                        path: e.path.clone(),
                        unavailable: e.unavailable,
                    })
                    .collect()
            };
            Presence::start(queue, move || {
                ctx.request_repaint_after_for(tags::GATHER, ViewportId::ROOT);
            })
        };
        let next: NextTrack = {
            let (state, ctx) = (state.clone(), ctx.clone());
            let asker = presence.asker().clone();
            Arc::new(move |id| {
                let (next, skipped) = next_track(&state, id, presence::there);
                if skipped > 0 {
                    asker.greyed();
                    asker.check();
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint_of(Win::Playlist.id());
                }
                next
            })
        };
        let local: LocalFile = {
            let state = state.clone();
            Arc::new(move |address| {
                let id = suno::id_of(address)?;
                let library = state.lock().unwrap().library.as_ref()?.snapshot();
                // The disk is asked without holding up the windows.
                library::suno_file(&library.tracks, &id).filter(|f| presence::there(f))
            })
        };
        let hooks = Hooks { next, local };
        let engine = open_engine(&ctx, &mut state.lock().unwrap(), hooks.clone());
        {
            let mut s = state.lock().unwrap();
            let wake = {
                let ctx = ctx.clone();
                move || ctx.request_repaint_of(Win::Library.id())
            };
            s.library = Some(Library::start(
                data_dir.clone(),
                s.library_config.clone(),
                s.library_ui.query.clone(),
                wake,
                {
                    let asker = presence.asker().clone();
                    move || asker.check()
                },
            ));
        }
        let tags = TagReader::new(ctx.clone());
        let rate = engine.as_ref().map_or(48_000, |e| e.out_format().rate);
        // Restored entries: refresh tags, find files that are gone.
        let (saved_queue_version, saved_state) = {
            let s = state.lock().unwrap();
            for e in s.queue.entries() {
                tags.request(e.id, e.path.clone());
            }
            (s.queue_version, None)
        };
        let mut app = Self {
            ctx,
            state,
            layout,
            engine,
            hooks,
            media: None,
            media_failed: false,
            drops: mpsc::channel(),
            takes_links: false,
            tags,
            presence,
            announced: None,
            announced_song: None,
            data_dir,
            saved_queue_version,
            queue_dirty_since: None,
            saved_state,
            state_dirty_since: None,
            state_written: Instant::now(),
            visualizer: Visualizer::new(rate),
            visual_buf: Vec::with_capacity(16 * 1024),
        };
        // What was just loaded counts as saved.
        let snapshot = app.snapshot(&app.state.lock().unwrap(), true);
        app.saved_state = Some(snapshot);
        app
    }

    /// Everything `stan.json` holds. With `for_comparison`, the position is
    /// left out while playing.
    fn snapshot(&self, s: &State, for_comparison: bool) -> SavedState {
        let playing = s.status.state == PlayState::Playing;
        SavedState {
            language: Some(lang::current()),
            device: s.device.clone(),
            volume: s.volume,
            repeat: s.queue.repeat,
            show_remaining: s.show_remaining,
            vis_mode: s.vis_mode,
            eq: s.eq.clone(),
            eq_presets: s.eq_presets.clone(),
            eq_preset: s.eq_preset.clone(),
            current: s.queue.current(),
            // The radio is always live.
            position_secs: if (for_comparison && playing) || s.status.live() {
                0
            } else {
                s.position().as_secs()
            },
            shuffle_order: s.queue.shuffle_order(),
            layout: Some(self.layout.lock().unwrap().to_saved()),
            library: s.library_config.clone(),
            library_view: s.library_ui.query.view,
            library_sort: s.library_ui.query.sort,
            library_radio: s.library_ui.radio,
            stations: s.stations.clone(),
            playlists: s.playlists.clone(),
        }
    }

    /// Writes the queue and the state a moment after they last changed
    /// (or right away with `now`, on exit).
    fn persist(&mut self, ctx: &egui::Context, s: &State, now: bool) {
        let Some(dir) = self.data_dir.clone() else {
            return;
        };
        let t = Instant::now();
        let mut wake: Option<Duration> = None;

        if s.queue_version != self.saved_queue_version {
            let since = *self.queue_dirty_since.get_or_insert(t);
            if now || t - since >= SAVE_DELAY {
                if persist::save_queue(&dir, s.queue.entries()).is_ok() {
                    self.saved_queue_version = s.queue_version;
                }
                self.queue_dirty_since = None;
            } else {
                wake = Some(SAVE_DELAY - (t - since));
            }
        }

        let compare = self.snapshot(s, true);
        let playing = s.status.state == PlayState::Playing;
        let position_due = playing && t - self.state_written >= POSITION_SAVE_EVERY;
        if now || position_due || self.saved_state.as_ref() != Some(&compare) {
            let since = *self.state_dirty_since.get_or_insert(t);
            if now || position_due || t - since >= SAVE_DELAY {
                let _ = persist::save_state(&dir, &self.snapshot(s, false));
                self.saved_state = Some(compare);
                self.state_dirty_since = None;
                self.state_written = t;
            } else {
                let left = SAVE_DELAY - (t - since);
                wake = Some(wake.map_or(left, |w| w.min(left)));
            }
        }
        if playing {
            // Also when minimized: the next position save.
            let left = POSITION_SAVE_EVERY.saturating_sub(t - self.state_written);
            let left = left.max(Duration::from_millis(100));
            wake = Some(wake.map_or(left, |w| w.min(left)));
        }
        if let Some(w) = wake {
            ctx.request_repaint_after(w);
        }
    }

    /// Replaces the engine with one on the chosen device and goes on from
    /// where the old one was.
    fn change_device(&mut self, s: &mut State) {
        let was = self.engine.as_mut().map(Engine::status);
        self.drop_engine();
        self.engine = open_engine(&self.ctx, s, self.hooks.clone());
        match (self.engine.as_mut(), was) {
            (Some(engine), Some(was)) => {
                engine.take_over(&was);
                self.visualizer = Visualizer::new(engine.out_format().rate);
            }
            (None, Some(was)) => self.no_sound(s, &was),
            _ => {}
        }
    }

    /// The device is gone. The place in the track is kept for "Play", which
    /// tries the same device again.
    fn device_lost(&mut self, s: &mut State) {
        let Some(was) = self.engine.as_mut().map(Engine::status) else {
            return;
        };
        self.drop_engine();
        let name = match &s.device {
            Some(d) => lang::device_missing(&d.name),
            None => lang::t().device_gone.to_owned(),
        };
        s.error = Some(lang::sound_error(&name));
        self.no_sound(s, &was);
    }

    fn no_sound(&mut self, s: &mut State, was: &Status) {
        if was.state != PlayState::Stopped {
            s.resume_at = Some(was.position);
        }
        s.status.state = PlayState::Stopped;
        self.update_media(s, false);
    }

    fn drop_engine(&mut self) {
        // Waits for the decoder thread, which may be waiting for the state
        // that is locked right here.
        if let Some(mut old) = self.engine.take() {
            old.stop();
            std::thread::spawn(move || drop(old));
        }
    }

    fn play_index(&mut self, s: &mut State, index: usize, position: Duration) {
        if self.engine.is_none() {
            self.engine = open_engine(&self.ctx, s, self.hooks.clone());
            if let Some(e) = &self.engine {
                self.visualizer = Visualizer::new(e.out_format().rate);
            }
        }
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        let Some(e) = s.queue.entries().get(index) else {
            return;
        };
        engine.play(e.id, &e.path, position);
        s.queue.set_current(Some(index));
        s.resume_at = None;
        s.unreachable = None;
    }

    /// Moves within the current track and keeps the playback state: playing
    /// goes on playing from there, paused stays paused there, stopped only
    /// remembers where "play" will start.
    fn seek(&mut self, s: &mut State, state: PlayState, pos: Duration) {
        let Some(i) = s.queue.current() else {
            return;
        };
        // On the radio there is no other place to go to.
        if s.duration().is_none() && is_address(&s.queue.entries()[i].path) {
            return;
        }
        match state {
            PlayState::Playing => self.play_index(s, i, pos),
            PlayState::Paused => {
                if let (Some(engine), Some(e)) = (self.engine.as_mut(), s.queue.entries().get(i)) {
                    engine.seek_paused(e.id, &e.path, pos);
                }
            }
            PlayState::Stopped => s.resume_at = (!pos.is_zero()).then_some(pos),
        }
    }

    /// After a restart the current track counts as paused at `resume_at`.
    fn resume_restored(&mut self, s: &mut State) -> bool {
        match (s.resume_at, s.queue.current()) {
            (Some(pos), Some(i)) if s.status.state == PlayState::Stopped => {
                self.play_index(s, i, pos);
                true
            }
            _ => false,
        }
    }

    /// Carries out one action.
    fn act(&mut self, s: &mut State, action: Action) {
        let state = self
            .engine
            .as_ref()
            .map_or(PlayState::Stopped, |_| s.status.state);
        let current = s.queue.current();
        match action {
            Action::Play(i) => self.play_index(s, i, Duration::ZERO),
            Action::PlayButton => match state {
                PlayState::Paused => self.engine.as_mut().map_or((), Engine::resume),
                // Winamp: Play while playing restarts the track.
                PlayState::Playing => {
                    if let Some(i) = current {
                        self.play_index(s, i, Duration::ZERO);
                    }
                }
                PlayState::Stopped => {
                    if !self.resume_restored(s)
                        && let Some(i) = current.or_else(|| s.queue.after_end())
                    {
                        self.play_index(s, i, Duration::ZERO);
                    }
                }
            },
            Action::Pause => match state {
                PlayState::Playing => self.engine.as_mut().map_or((), Engine::pause),
                PlayState::Paused => self.engine.as_mut().map_or((), Engine::resume),
                PlayState::Stopped => {
                    self.resume_restored(s);
                }
            },
            Action::PlayPause => match state {
                PlayState::Playing => self.engine.as_mut().map_or((), Engine::pause),
                PlayState::Paused => self.engine.as_mut().map_or((), Engine::resume),
                PlayState::Stopped => self.act(s, Action::PlayButton),
            },
            Action::Stop => {
                s.resume_at = None;
                s.unreachable = None;
                if let Some(e) = self.engine.as_mut() {
                    e.stop();
                }
            }
            Action::Next => {
                if let Some(i) = s.queue.next() {
                    self.play_index(s, i, Duration::ZERO);
                }
            }
            Action::Previous => match s.queue.previous(if s.status.live() {
                Duration::ZERO
            } else {
                s.position()
            }) {
                Previous::Restart => {
                    if let Some(i) = current {
                        self.play_index(s, i, Duration::ZERO);
                    }
                }
                Previous::Track(i) => self.play_index(s, i, Duration::ZERO),
            },
            Action::SeekTo(pos) => self.seek(s, state, pos),
            Action::SeekBy(step, forward) => {
                let pos = s.position();
                let pos = if forward {
                    pos + step
                } else {
                    pos.saturating_sub(step)
                };
                let end = s.duration();
                if end.is_none_or(|end| pos < end) {
                    self.seek(s, state, pos);
                }
            }
            Action::Volume(v) => {
                s.volume = v;
                if let Some(e) = self.engine.as_ref() {
                    e.set_volume(v);
                }
            }
            Action::ToggleShuffle => {
                let on = !s.queue.shuffle();
                s.queue.set_shuffle(on);
                s.queue_version += 1;
            }
            Action::CycleRepeat => {
                s.queue.repeat = match s.queue.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
            }
            Action::Add(paths, play) => {
                let addresses = paths.iter().filter(|p| is_address(p)).count();
                if addresses > 0 {
                    s.set_note(lang::addresses_added(addresses), false);
                }
                let files = expand(&paths);
                if files.skipped_urls > 0 {
                    s.set_note(lang::skipped_urls(files.skipped_urls), false);
                }
                let first = s.queue.len();
                s.queue.push(files.entries);
                s.queue_version += 1;
                for e in &s.queue.entries()[first..] {
                    self.tags.request(e.id, e.path.clone());
                }
                // The network waits for "play" (NOTES, decision 49).
                let on_disk = |e: &Entry| !is_address(&e.path);
                if play && s.queue.entries().get(first).is_some_and(on_disk) {
                    self.play_index(s, first, Duration::ZERO);
                } else if state == PlayState::Stopped && current.is_none() && first == 0 {
                    s.queue.set_current((!s.queue.is_empty()).then_some(0));
                }
            }
            Action::EqChanged => {
                if let Some(e) = self.engine.as_ref() {
                    e.set_eq(&s.eq);
                }
            }
            Action::RemoveMany(ids) => {
                let ids = ids.into_iter().collect();
                let indices = s.queue.indices_of(&ids);
                s.queue.remove_many(&indices);
                s.playlist_sel.ids.retain(|id| !ids.contains(id));
                s.queue_version += 1;
            }
            Action::MoveBlock(ids, slot) => {
                let indices = s.queue.indices_of(&ids.into_iter().collect());
                s.queue.move_block(&indices, slot);
                s.queue_version += 1;
            }
            Action::Clear => {
                if let Some(e) = self.engine.as_mut() {
                    e.stop();
                }
                s.queue.clear();
                s.resume_at = None;
                s.playlist_file = None;
                s.queue_version += 1;
            }
            Action::Playlist(request) => {
                let state = self.state.clone();
                playlists::start(&self.ctx, &state, s, request);
            }
            Action::LoadPlaylist {
                entries,
                file,
                append,
            } => {
                let first = if append { s.queue.len() } else { 0 };
                if !append {
                    if let Some(e) = self.engine.as_mut() {
                        e.stop();
                    }
                    s.queue.clear();
                    s.playlist_sel = PlaylistSelection::default();
                    s.resume_at = None;
                    s.playlist_file = Some(file);
                }
                s.queue.push(entries);
                s.queue_version += 1;
                for e in &s.queue.entries()[first..] {
                    self.tags.request(e.id, e.path.clone());
                }
                // Music keeps playing, now from the new playlist; when
                // nothing played, it waits at its first track.
                if first == 0
                    && let Some(i) = s.queue.after_end()
                {
                    if state == PlayState::Playing {
                        self.play_index(s, i, Duration::ZERO);
                    } else {
                        s.queue.set_current(Some(i));
                    }
                }
            }
            Action::Insert(entries, place) => {
                let n = entries.len();
                let was_empty = s.queue.is_empty();
                let first = match place {
                    Placement::End | Placement::EndAndPlay => {
                        let first = s.queue.len();
                        s.queue.push(entries);
                        first
                    }
                    Placement::Next => {
                        let first = current.map_or(s.queue.len(), |c| c + 1);
                        s.queue.insert_next(entries);
                        first
                    }
                    Placement::At(at) => {
                        let at = at.min(s.queue.len());
                        s.queue.insert(at, entries);
                        at
                    }
                };
                if n == 0 {
                    return;
                }
                s.queue_version += 1;
                for e in &s.queue.entries()[first..first + n] {
                    if e.title.is_none() && e.duration.is_none() {
                        self.tags.request(e.id, e.path.clone());
                    }
                }
                if place == Placement::EndAndPlay {
                    self.play_index(s, first, Duration::ZERO);
                } else if state == PlayState::Stopped && was_empty {
                    s.queue.set_current(Some(0));
                }
            }
            Action::Scale(scale) => {
                chrome::set_scale(&self.ctx, &mut self.layout.lock().unwrap(), scale);
            }
            Action::Snapping(points) => self.layout.lock().unwrap().set_threshold(points),
            Action::Language(l) => {
                lang::set(l);
                // Made in the old language.
                s.queue_summary.0 = u64::MAX;
                s.note = None;
            }
            Action::Device(d) => {
                let same = self.engine.as_ref().is_some_and(|e| e.device() == d.id);
                s.device = Some(d);
                if !same {
                    self.change_device(s);
                }
            }
            Action::SaveBackup | Action::RestoreBackup => {
                if let Some(dir) = self.data_dir.clone()
                    && !s.file_dialog
                {
                    s.file_dialog = true;
                    let ctx = self.ctx.clone();
                    self.persist(&ctx, s, true);
                    let state = self.state.clone();
                    let save = matches!(action, Action::SaveBackup);
                    std::thread::spawn(move || {
                        if save {
                            save_backup(&state, &dir);
                        } else {
                            pick_backup(&ctx, &state);
                        }
                        state.lock().unwrap().file_dialog = false;
                        for w in chrome::CHILDREN {
                            ctx.request_repaint_of(w.id());
                        }
                    });
                }
            }
            Action::ShowLicenses => {
                if let Some(dir) = about::licenses_folder() {
                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                }
            }
            Action::ShowLogs => {
                if let Some(dir) = &self.data_dir {
                    let logs = log::folder(dir);
                    let _ = std::fs::create_dir_all(&logs);
                    let _ = std::process::Command::new("explorer").arg(logs).spawn();
                }
            }
            Action::PlayStation(station) => {
                let there = s
                    .queue
                    .entries()
                    .iter()
                    .position(|e| e.path == station.path);
                match there {
                    Some(i) => self.play_index(s, i, Duration::ZERO),
                    None => self.act(s, Action::Insert(vec![station], Placement::EndAndPlay)),
                }
            }
            Action::AddStations(entries) => {
                let new: Vec<Station> = entries
                    .iter()
                    .filter_map(Station::from_entry)
                    .filter(|station| stations::add(&mut s.stations, station.clone()))
                    .collect();
                if !new.is_empty() {
                    // Not hidden by what was searched for.
                    s.library_ui.query.text.clear();
                }
                match new.as_slice() {
                    [] => s.set_note(lang::t().station_exists.to_owned(), false),
                    [one] => s.set_note(lang::station_added(&one.title()), false),
                    more => s.set_note(lang::stations_added(more.len()), false),
                }
            }
            Action::ResetLayout => {
                chrome::reset_layout(&self.ctx, &mut self.layout.lock().unwrap());
            }
            Action::LibraryFolders => {
                let mut l = self.layout.lock().unwrap();
                if !l.is_open(Win::Library) {
                    chrome::set_open(&mut l, Win::Library, true);
                }
                s.library_ui.settings = true;
            }
            Action::CheckFiles => self.presence.asker().check(),
            Action::LibraryAddFolders(dirs) => {
                let mut changed = false;
                for d in dirs {
                    let d = std::path::absolute(&d).unwrap_or(d);
                    changed |= s.library_config.add_root(d);
                }
                if changed {
                    s.library_config_changed();
                }
            }
        }
    }

    /// Engine status into the shared state: current track, tags, end of
    /// playback, unplayable files. Returns whether the lists look different now.
    fn sync_status(&mut self, s: &mut State) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            return false;
        };
        let failed = engine.take_failed();
        let unreachable = engine.take_unreachable();
        let status = engine.status();
        let mut learned = false;
        for id in &failed {
            if let Some(i) = s.queue.index_of(*id) {
                s.queue.set_unavailable(i, true);
            }
        }
        for (id, problem) in unreachable {
            if let Some(i) = s.queue.index_of(id) {
                let name = s.queue.entries()[i].display_title();
                s.unreachable = Some(lang::unreachable(&name, problem));
            }
        }
        if !failed.is_empty() {
            // Maybe a whole drive or folder is gone.
            self.presence.asker().greyed();
            self.presence.asker().check();
        }
        if let Some(id) = status.track
            && let Some(i) = s.queue.index_of(id)
        {
            if s.queue.current() != Some(i) {
                s.queue.set_current(Some(i));
            }
            if let (Some(info), Some(path)) = (&status.info, &status.path)
                && let Some(name) = info.station.as_ref().filter(|_| info.live)
            {
                learned |= stations::learn_name(&mut s.stations, path, name);
            }
            if let (Some(info), Some(e)) = (&status.info, s.queue.entry_mut(i))
                && e.title.is_none()
                && e.duration.is_none()
            {
                if info.live {
                    // The song is on air now; the entry is the station.
                    e.title = info.station.clone();
                } else {
                    e.title = info.title.clone();
                    e.artist = info.artist.clone();
                    e.duration = info.duration;
                }
                learned |= e.title.is_some() || e.duration.is_some();
                // Of files the tag reader tells. An address is only known
                // once it has played, so it goes into the queue file now.
                if is_address(&e.path) && (e.title.is_some() || e.duration.is_some()) {
                    s.queue_version += 1;
                }
            }
            // A greyed out track started by hand plays: its file is back.
            if status.track != self.announced {
                s.queue.set_unavailable(i, false);
            }
        }
        let changed = status.track != self.announced;
        let state_changed = status.state != s.status.state;
        s.status = status;
        let song = s.status.info.as_ref().filter(|i| i.live);
        let song = song.and_then(|i| i.title.clone());
        let new_song = song != self.announced_song;
        if changed || state_changed || new_song {
            self.update_media(s, changed || new_song);
            self.announced = s.status.track;
            self.announced_song = song;
        }
        changed || learned || !failed.is_empty()
    }

    fn update_media(&mut self, s: &State, metadata: bool) {
        let Some(media) = self.media.as_mut() else {
            return;
        };
        if metadata && let Some(e) = s.queue.current_entry() {
            let title = e.title.clone().unwrap_or_else(|| e.fallback_title());
            if let Some(info) = s.status.info.as_ref().filter(|i| i.live) {
                match &info.title {
                    Some(song) => media.set_metadata(song, &title, "", None),
                    None => media.set_metadata(&title, "", "", None),
                }
                media.set_playback(s.status.state, s.status.position);
                return;
            }
            let album = s
                .status
                .info
                .as_ref()
                .and_then(|i| i.album.clone())
                .unwrap_or_default();
            media.set_metadata(
                &title,
                e.artist.as_deref().unwrap_or(""),
                &album,
                e.duration,
            );
        }
        media.set_playback(s.status.state, s.status.position);
    }

    /// The settings, behind the button in the title bar and its right click.
    fn settings_menu(&self, frame: &chrome::Frame) {
        let opened = frame.menu.as_ref().is_some_and(egui::Response::clicked);
        if opened || frame.title.secondary_clicked() {
            menu::opened(&self.ctx);
            // Windows may take its time (Bluetooth), so not here.
            let (ctx, state) = (self.ctx.clone(), self.state.clone());
            std::thread::spawn(move || {
                let list = devices::list();
                state.lock().unwrap().devices = list;
                ctx.request_repaint_of(ViewportId::ROOT);
            });
        }
        let now = {
            let s = self.state.lock().unwrap();
            let l = self.layout.lock().unwrap();
            let playing_on = || Some(self.engine.as_ref()?.device().to_owned());
            menu::Now {
                scale: l.scale(),
                snap: l.threshold(),
                devices: s.devices.clone(),
                device: match &s.device {
                    Some(d) => Some(d.id.clone()),
                    None => playing_on(),
                },
            }
        };
        let mut chosen = None;
        let mut items = |ui: &mut egui::Ui| {
            if let Some(a) = menu::settings(ui, &now) {
                chosen = Some(a);
            }
        };
        if let Some(button) = &frame.menu {
            egui::Popup::menu(button)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(&mut items);
        }
        egui::Popup::context_menu(&frame.title)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(&mut items);
        if let Some(a) = chosen {
            push_action(&self.ctx, &self.state, a);
        }
    }

    fn media_action(event: MediaControlEvent) -> Option<Action> {
        Some(match event {
            MediaControlEvent::Play => Action::PlayPause,
            MediaControlEvent::Pause | MediaControlEvent::Toggle => Action::PlayPause,
            MediaControlEvent::Stop => Action::Stop,
            MediaControlEvent::Next => Action::Next,
            MediaControlEvent::Previous => Action::Previous,
            MediaControlEvent::Seek(d) => Action::SeekBy(SEEK_STEP, d == SeekDirection::Forward),
            MediaControlEvent::SeekBy(d, by) => Action::SeekBy(by, d == SeekDirection::Forward),
            MediaControlEvent::SetPosition(p) => Action::SeekTo(p.0),
            _ => return None,
        })
    }
}

impl eframe::App for LamaApp {
    /// Runs before every pass and also while minimized (on wake-ups):
    /// actions, media keys, engine status.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        diag::player_logic();
        chrome::track_minimized(ctx, &mut self.layout.lock().unwrap());
        if self.media.is_none() && !self.media_failed {
            match Media::new(ctx, chrome::ROOT_TITLE) {
                Ok(m) => self.media = Some(m),
                Err(_) => self.media_failed = true,
            }
        }

        let state = self.state.clone();
        let mut s = state.lock().unwrap();
        for (win, what) in self.drops.1.try_iter() {
            take_drop(&mut s, win, what);
        }
        if let Some(media) = self.media.as_ref() {
            for event in media.events() {
                if let Some(a) = Self::media_action(event) {
                    s.actions.push(a);
                }
            }
        }
        // Only what is shown (and saved) counts as a change: after a start the
        // whole queue is read again, and mostly nothing is new.
        let shown = |e: &Entry| {
            let secs = e.duration.map(|d| d.as_secs());
            (e.display_title(), secs, e.unavailable)
        };
        let mut tagged = false;
        let mut greyed = false;
        let results = self.tags.results();
        let news = self.presence.news();
        let index = if results.is_empty() && news.is_empty() {
            HashMap::new()
        } else {
            s.queue.index_by_id()
        };
        for (id, tags) in results {
            let Some(&i) = index.get(&id) else {
                continue;
            };
            let Some(e) = s.queue.entry_mut(i) else {
                continue;
            };
            let before = shown(e);
            match tags {
                Some(t) => {
                    e.title = t.title;
                    e.artist = t.artist;
                    e.duration = t.duration;
                }
                // Neither lofty nor FFmpeg can read it: greyed out (SPEC section 4).
                None => {
                    e.unavailable = true;
                    greyed = true;
                }
            }
            tagged |= shown(e) != before;
        }
        for n in news {
            let (News::Gone(id) | News::Back(id, _)) = n;
            let Some(e) = index.get(&id).and_then(|&i| s.queue.entry_mut(i)) else {
                continue;
            };
            let before = shown(e);
            match n {
                News::Gone(_) => {
                    e.unavailable = true;
                    greyed = true;
                }
                News::Back(_, tags) => {
                    e.unavailable = false;
                    match tags {
                        Some(t) => {
                            e.title = t.title;
                            e.artist = t.artist;
                            e.duration = t.duration;
                        }
                        None => self.tags.request(id, e.path.clone()),
                    }
                }
            }
            tagged |= shown(e) != before;
        }
        if greyed {
            self.presence.asker().greyed();
        }
        if tagged {
            s.queue_version += 1;
        }
        let actions = std::mem::take(&mut s.actions);
        // A look at the files shows nothing by itself.
        let acted = actions.iter().any(|a| !matches!(a, Action::CheckFiles));
        for a in actions {
            self.act(&mut s, a);
        }
        if self.engine.as_ref().is_some_and(Engine::lost) {
            self.device_lost(&mut s);
        }
        let changed = self.sync_status(&mut s);
        if acted || changed || tagged {
            for w in chrome::CHILDREN {
                ctx.request_repaint_of(w.id());
            }
        }

        // Wake-ups: once a second for the clock while visible and playing;
        // when minimized only at the end of the track (to follow track
        // changes for the overlay). No timers otherwise (SPEC section 10).
        if s.status.state == PlayState::Playing {
            let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            let wait = if minimized {
                let left = s
                    .status
                    .info
                    .as_ref()
                    .and_then(|i| i.duration)
                    .map_or(Duration::from_secs(5), |d| {
                        d.saturating_sub(s.status.position)
                    });
                left.max(Duration::from_millis(200))
            } else if s.status.connecting {
                Duration::from_millis(100)
            } else {
                Duration::from_secs(1)
            };
            ctx.request_repaint_after(wait);
        }
        // The engine hands samples over only while someone can see them.
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let watching =
            s.status.state == PlayState::Playing && !minimized && s.vis_mode != VisMode::Off;
        if let Some(e) = self.engine.as_ref() {
            e.set_visual(watching);
        }
        if s.status.state == PlayState::Stopped {
            self.visualizer.clear();
        }
        self.persist(ctx, &s, false);
    }

    /// Last chance to save: queue, track, position, windows.
    fn on_exit(&mut self) {
        diag::write(self.engine.as_ref().map_or(0, |e| e.underruns()));
        let state = self.state.clone();
        let s = state.lock().unwrap();
        let ctx = egui::Context::default();
        self.persist(&ctx, &s, true);
        drop(s);
        // Waits for the index to be written.
        let library = state.lock().unwrap().library.take();
        drop(library);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        diag::player_ui(self.state.lock().unwrap().status.state == PlayState::Playing);
        let ctx = ui.ctx().clone();
        let frame = chrome::window_frame(ui, &self.layout, Win::Player);
        self.settings_menu(&frame);
        if frame.close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if frame.minimize {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        chrome::apply_pending_layout(&ctx, &mut self.layout.lock().unwrap());

        // Visualizer: only while playing in a visible window, ~60 times a second.
        {
            let s = self.state.lock().unwrap();
            if s.status.state == PlayState::Playing
                && s.vis_mode != VisMode::Off
                && let Some(e) = self.engine.as_mut()
            {
                self.visual_buf.clear();
                e.take_visual(&mut self.visual_buf);
                if s.status.connecting {
                    // Silence, not the last sound for as long as it takes.
                    let samples = e.out_format().rate as usize / 60;
                    self.visual_buf.resize(samples, 0.0);
                }
                self.visualizer.push(&self.visual_buf);
                self.visualizer.update(ctx.input(|i| i.time));
                // Nobody sees the bars of a minimized window.
                if !ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        }
        let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(frame.content));
        player_content(&mut content_ui, &self.state, &self.layout, &self.visualizer);
        window_input(ui, &self.state, Win::Player);

        // Child windows must be declared on every pass of the player.
        let mut layout = self.layout.lock().unwrap();
        for w in chrome::CHILDREN {
            if !layout.is_open(w) {
                continue;
            }
            let builder = chrome::child_builder(&layout, w);
            let (state, layout_ref) = (self.state.clone(), self.layout.clone());
            ctx.show_viewport_deferred(w.id(), builder, move |ui, _class| {
                child_ui(ui, &state, &layout_ref, w);
            });
        }
        let accept = |win: Win, window| accept_drops(&ctx, &self.drops.0, win, window);
        if !self.takes_links
            && let Some(root) = win32::find_thread_window(chrome::ROOT_TITLE)
        {
            self.takes_links = true;
            accept(Win::Player, root);
        }
        if chrome::setup_children(&ctx, &mut layout, accept) {
            ctx.request_repaint();
        }
    }
}

/// Lets a window take links as well as files.
fn accept_drops(
    ctx: &egui::Context,
    drops: &Sender<Dropped>,
    win: Win,
    window: win32::WindowHandle,
) {
    let (ctx, drops) = (ctx.clone(), drops.clone());
    let installed = drop_target::install(window, move |what| {
        let _ = drops.send((win, what));
        ctx.request_repaint_of(ViewportId::ROOT);
    });
    if !installed {
        log::line("cannot take dropped links");
    }
}

/// An engine on the chosen device, or an error to show.
fn open_engine(ctx: &egui::Context, s: &mut State, hooks: Hooks) -> Option<Engine> {
    let ctx = ctx.clone();
    let wake = move || ctx.request_repaint_of(ViewportId::ROOT);
    match Engine::new(s.device.as_ref(), hooks, wake) {
        Ok(e) => {
            e.set_volume(s.volume);
            e.set_eq(&s.eq);
            s.error = None;
            Some(e)
        }
        Err(e) => {
            log::line(&format!("no sound: {e}"));
            s.error = Some(lang::sound_error(&e));
            None
        }
    }
}

// --- Settings backup (each on a thread of its own) ------------------------------

#[cfg(windows)]
fn backup_dialog(kind: crate::win32::FileDialog, title: &str, name: &str) -> Option<PathBuf> {
    let files = crate::win32::FileKind {
        label: lang::t().backup_files,
        extensions: &["zip"],
    };
    crate::win32::pick_file(kind, files, title, None, name)
}

#[cfg(windows)]
fn save_backup(state: &StateRef, dir: &Path) {
    use crate::win32::{FileDialog, local_time};
    let [y, m, d, ..] = local_time();
    let name = format!("{} {y:04}-{m:02}-{d:02}.zip", lang::t().backup_name);
    let title = lang::t().save_backup_dialog;
    let Some(path) = backup_dialog(FileDialog::Save, title, &name) else {
        return;
    };
    match backup::save(dir, &path) {
        Ok(()) => {
            let text = lang::backup_saved(&playlist::name(&path));
            state.lock().unwrap().set_note(text, false);
        }
        Err(e) => show_error(&lang::backup_failed(&e.to_string())),
    }
}

#[cfg(windows)]
fn pick_backup(ctx: &egui::Context, state: &StateRef) {
    use crate::win32::{FileDialog, Message, message};
    let title = lang::t().restore_backup_dialog;
    let Some(path) = backup_dialog(FileDialog::Open, title, "") else {
        return;
    };
    match backup::load(&path) {
        Ok(backup) => {
            if message(lang::t().restore_question, Message::Question) {
                state.lock().unwrap().restore = Some(backup);
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            show_error(lang::t().not_a_backup);
        }
        Err(e) => show_error(&lang::restore_failed(&e.to_string())),
    }
}

#[cfg(not(windows))]
fn save_backup(_: &StateRef, _: &Path) {}
#[cfg(not(windows))]
fn pick_backup(_: &egui::Context, _: &StateRef) {}

/// What plays after entry `id`: the next one whose file is there. Those that
/// are not are greyed out on the way (and counted), so that music goes on
/// even if a drive with hundreds of tracks is unplugged. Runs on the decoder
/// thread.
fn next_track(
    state: &StateRef,
    id: EntryId,
    there: impl Fn(&Path) -> bool,
) -> (Option<(EntryId, PathBuf)>, usize) {
    let mut id = id;
    let mut skipped = 0;
    loop {
        let next = {
            let s = state.lock().unwrap();
            let index = s.queue.index_of(id);
            let next = index.and_then(|i| s.queue.after_end_from(i));
            next.map(|i| &s.queue.entries()[i])
                .map(|e| (e.id, e.path.clone()))
        };
        // The disk is asked without holding up the windows.
        match next {
            Some((next, path)) if !there(&path) => {
                let mut s = state.lock().unwrap();
                if let Some(i) = s.queue.index_of(next) {
                    s.queue.set_unavailable(i, true);
                }
                id = next;
                skipped += 1;
            }
            next => return (next, skipped),
        }
    }
}

// --- Input common to all windows ------------------------------------------------

/// Folders dropped onto the library window become library folders, and
/// addresses become stations if it shows those; all the rest goes to the end
/// of the queue.
fn take_drop(s: &mut State, win: Win, dropped: Vec<PathBuf>) {
    let dropped = if win == Win::Library && s.library_ui.shows_radio() {
        take_stations(s, dropped)
    } else {
        dropped
    };
    let (folders, rest): (Vec<_>, Vec<_>) = dropped
        .into_iter()
        .partition(|p| win == Win::Library && !is_address(p) && p.is_dir());
    if !folders.is_empty() {
        s.actions.push(Action::LibraryAddFolders(folders));
    }
    if !rest.is_empty() {
        let play = s.queue.is_empty();
        s.actions.push(Action::Add(rest, play));
    }
}

/// Makes stations of addresses, also those in playlists and shortcuts.
/// Returns what has none.
fn take_stations(s: &mut State, paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let rest = paths
        .into_iter()
        .filter(|p| {
            let entries = if is_address(p) || !p.is_dir() {
                expand(std::slice::from_ref(p)).entries
            } else {
                Vec::new()
            };
            let before = found.len();
            found.extend(entries.into_iter().filter(|e| is_address(&e.path)));
            found.len() == before
        })
        .collect();
    if !found.is_empty() {
        s.actions.push(Action::AddStations(found));
    }
    rest
}

/// Shortcuts (SPEC section 8) and files dropped from Explorer (links too:
/// `accept_drops`).
fn window_input(ui: &egui::Ui, state: &StateRef, win: Win) {
    let (keys, dropped) = ui.input(|i| {
        let keys: Vec<Action> = [
            (Key::Z, Action::Previous),
            (Key::X, Action::PlayButton),
            (Key::C, Action::Pause),
            (Key::V, Action::Stop),
            (Key::B, Action::Next),
            (Key::Space, Action::PlayPause),
            (Key::ArrowLeft, Action::SeekBy(SEEK_STEP, false)),
            (Key::ArrowRight, Action::SeekBy(SEEK_STEP, true)),
        ]
        .into_iter()
        .filter(|(k, _)| i.key_pressed(*k) && !i.modifiers.any())
        .map(|(_, a)| a)
        .collect();
        let dropped: Vec<PathBuf> = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        (keys, dropped)
    });
    if !dropped.is_empty() {
        let mut s = state.lock().unwrap();
        take_drop(&mut s, win, dropped);
        ui.ctx().request_repaint_of(ViewportId::ROOT);
    }
    // The user looks at Lama again: were files deleted or moved meanwhile?
    // (Noticed by the focus and by the mouse entering the window.)
    let (focused, inside) = ui.input(|i| {
        let focused = i.events.contains(&egui::Event::WindowFocused(true));
        (focused, i.pointer.has_pointer())
    });
    let inside_id = egui::Id::unique(("pointer inside", win.id()));
    let was_inside = ui.data_mut(|d| {
        let was = d.get_temp(inside_id).unwrap_or(false);
        d.insert_temp(inside_id, inside);
        was
    });
    if focused || (inside && !was_inside) {
        push_action(ui.ctx(), state, Action::CheckFiles);
    }
    // Typing into a text field (the library search) is not a shortcut.
    if ui.ctx().text_edit_focused() {
        return;
    }
    // Addresses copied in the browser.
    let pasted: Vec<PathBuf> = ui.input(|i| {
        let texts = i.events.iter().filter_map(|e| match e {
            egui::Event::Paste(text) => Some(playlist::addresses(text)),
            _ => None,
        });
        texts.flatten().collect()
    });
    if !pasted.is_empty() {
        let mut s = state.lock().unwrap();
        let rest = if win == Win::Library && s.library_ui.shows_radio() {
            take_stations(&mut s, pasted)
        } else {
            pasted
        };
        if !rest.is_empty() {
            s.actions.push(Action::Add(rest, false));
        }
        ui.ctx().request_repaint_of(ViewportId::ROOT);
    }
    for a in keys {
        push_action(ui.ctx(), state, a);
    }
    if ui.input(|i| i.modifiers.command && i.key_pressed(Key::Num0)) {
        push_action(ui.ctx(), state, Action::ResetLayout);
    }
}

/// Files and folders (recursively, audio only) in a stable order; playlist
/// files give their tracks.
fn expand(paths: &[PathBuf]) -> playlist::Loaded {
    fn walk(dir: &Path, out: &mut Vec<Entry>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut items: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
        items.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        for p in items {
            if p.is_dir() {
                walk(&p, out);
            } else if library::is_audio(&p) {
                out.push(Entry::new(p));
            }
        }
    }
    let mut out = playlist::Loaded::default();
    for p in paths {
        // Full paths: relative ones (command line) would point somewhere
        // else once the queue file is read back from the data folder.
        if is_address(p) {
            out.entries.push(Entry::new(p.clone()));
            continue;
        }
        let p = &std::path::absolute(p).unwrap_or_else(|_| p.clone());
        if p.is_dir() {
            walk(p, &mut out.entries);
        } else if let Some(address) = playlist::shortcut(p) {
            out.entries.push(Entry::new(address));
        } else if playlist::is_readable(p)
            && let Ok(mut list) = playlist::load(p)
        {
            out.entries.append(&mut list.entries);
            out.skipped_urls += list.skipped_urls;
        } else {
            out.entries.push(Entry::new(p.clone()));
        }
    }
    out
}

/// "42 utwory, 2:31:05"; a plus when some lengths are not known.
fn queue_summary(entries: &[Entry]) -> String {
    let count = lang::tracks(entries.len());
    let secs: u64 = entries
        .iter()
        .filter_map(|e| e.duration)
        .map(|d| d.as_secs())
        .sum();
    if secs == 0 {
        return count;
    }
    let more = if entries.iter().all(|e| e.duration.is_some()) {
        ""
    } else {
        "+"
    };
    if secs < 3600 {
        format!("{count}, {}:{:02}{more}", secs / 60, secs % 60)
    } else {
        let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
        format!("{count}, {h}:{m:02}:{s:02}{more}")
    }
}

pub(crate) fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// Listening to the radio takes hours.
fn hms(d: Duration) -> String {
    let s = d.as_secs();
    if s < 3600 {
        return mmss(d);
    }
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

// --- Player window --------------------------------------------------------------

fn player_content(ui: &mut egui::Ui, state: &StateRef, layout: &LayoutRef, vis: &Visualizer) {
    let ctx = ui.ctx().clone();
    let mut actions: Vec<Action> = Vec::new();
    let mut s = state.lock().unwrap();

    // Title and time.
    let duration = s.duration();
    let live = s.status.live() && s.status.state != PlayState::Stopped;
    let error = s.error.as_ref().or(s.unreachable.as_ref());
    let (title, title_color) = match (error, s.queue.current_entry()) {
        (Some(err), _) => (err.clone(), ERROR),
        (None, Some(e)) => {
            let n = s.queue.current().map_or(0, |i| i + 1);
            let song = s.status.info.as_ref().filter(|_| live);
            let song = song.and_then(|i| i.title.clone());
            let shown = song.unwrap_or_else(|| e.display_title());
            (format!("{n}. {shown}"), GREEN)
        }
        (None, None) => (lang::t().drop_here.to_owned(), UNAVAILABLE),
    };
    let playing = s.status.state == PlayState::Playing;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let time = if live {
                hms(s.position())
            } else if s.show_remaining {
                duration.map_or_else(
                    || mmss(s.position()),
                    |d| format!("-{}", mmss(d.saturating_sub(s.position()))),
                )
            } else {
                mmss(s.position())
            };
            let resp = ui.add(
                egui::Label::new(RichText::new(time).monospace().size(15.0).color(GREEN))
                    .sense(Sense::click()),
            );
            if resp.clicked() {
                s.show_remaining = !s.show_remaining;
            }
            let shown = scrolling_title(ui, &title, title_color, playing);
            if s.error.is_some() {
                shown.on_hover_text(format!("{title}\n{}", lang::sound_help()));
            } else if s.unreachable.is_some() {
                shown.on_hover_text(&title);
            }
        });
    });

    // Visualizer strip: click to switch bars / oscilloscope / off.
    let (vis_rect, vis_resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    if vis_resp.clicked() {
        s.vis_mode = s.vis_mode.next();
    }
    vis.paint(ui.painter(), vis_rect, s.vis_mode);
    vis_resp.on_hover_text(lang::t().visualizer);

    // Progress bar: click or drag to seek.
    let (bar, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::click_and_drag());
    let painter = ui.painter();
    if s.status.connecting || live {
        // No place to go to: what goes on instead of the progress.
        let station = s.queue.current_entry().map(Entry::display_title);
        let (text, color) = if s.status.connecting {
            (lang::t().connecting.to_owned(), CURRENT)
        } else {
            let station = station.unwrap_or_default();
            (format!("{} · {station}", lang::t().live), GREEN)
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(10.0), color);
        let at = pos2(bar.left(), bar.center().y - galley.size().y / 2.0 - 1.0);
        painter.galley(at, galley, color);
    } else {
        painter.rect_filled(bar, CornerRadius::same(2), PANEL);
    }
    if let Some(d) = duration.filter(|d| !d.is_zero() && !s.status.connecting) {
        let mut frac = (s.position().as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0);
        let pointer = resp.interact_pointer_pos();
        if (resp.dragged() || resp.clicked() || resp.drag_stopped())
            && let Some(p) = pointer
        {
            frac = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
            if resp.clicked() || resp.drag_stopped() {
                actions.push(Action::SeekTo(d.mul_f32(frac)));
            }
        }
        let mut done = bar;
        done.set_width(bar.width() * frac);
        painter.rect_filled(done, CornerRadius::same(2), SELECTION);
        let knob = Rect::from_center_size(pos2(done.right(), bar.center().y), vec2(4.0, 10.0));
        painter.rect_filled(knob, CornerRadius::same(1), GREEN);
    }

    // Transport buttons, shuffle, repeat.
    const TRANSPORT: Vec2 = vec2(36.0, 24.0);
    const TOGGLE: Vec2 = vec2(32.0, 24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for (icon, action, hint) in [
            (Icon::Prev, Action::Previous, lang::t().previous),
            (Icon::Play, Action::PlayButton, lang::t().play_button),
            (Icon::Pause, Action::Pause, lang::t().pause),
            (Icon::Stop, Action::Stop, lang::t().stop),
            (Icon::Next, Action::Next, lang::t().next),
        ] {
            if icons::classic_button(ui, TRANSPORT, Face::Icon(icon), hint, None)
                .on_hover_text(hint)
                .clicked()
            {
                actions.push(action);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let (repeat_icon, repeat_on) = match s.queue.repeat {
                Repeat::Off => (Icon::Repeat, false),
                Repeat::All => (Icon::Repeat, true),
                Repeat::One => (Icon::RepeatOne, true),
            };
            if icons::classic_button(
                ui,
                TOGGLE,
                Face::Icon(repeat_icon),
                lang::t().repeat,
                Some(repeat_on),
            )
            .on_hover_text(lang::t().repeat_hint)
            .clicked()
            {
                actions.push(Action::CycleRepeat);
            }
            if icons::classic_button(
                ui,
                TOGGLE,
                Face::Icon(Icon::Shuffle),
                lang::t().shuffle,
                Some(s.queue.shuffle()),
            )
            .on_hover_text(lang::t().shuffle)
            .clicked()
            {
                actions.push(Action::ToggleShuffle);
            }
        });
    });

    // Volume and the other windows.
    ui.horizontal(|ui| {
        let mut volume = s.volume;
        ui.spacing_mut().slider_width = 120.0;
        if ui
            .add(egui::Slider::new(&mut volume, 0.0..=1.0).show_value(false))
            .on_hover_text(lang::t().volume)
            .changed()
        {
            actions.push(Action::Volume(volume));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let mut l = layout.lock().unwrap();
            for (w, label) in [
                (Win::Library, lang::t().library_short),
                (Win::Playlist, "PL"),
                (Win::Eq, "EQ"),
            ] {
                let open = l.is_open(w);
                if icons::classic_button(ui, vec2(34.0, 20.0), Face::Text(label), label, Some(open))
                    .clicked()
                {
                    chrome::set_open(&mut l, w, !open);
                }
            }
        });
    });
    drop(s);
    for a in actions {
        push_action(&ctx, state, a);
    }
}

/// The track title; when it does not fit, it scrolls by whole characters
/// (SPEC section 10: stepwise, no smooth animation), only while playing.
fn scrolling_title(ui: &mut egui::Ui, text: &str, color: Color32, playing: bool) -> egui::Response {
    const STEP_SECS: f64 = 0.4;
    let font = FontId::proportional(14.0);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    let shown = if galley.size().x <= rect.width() || !playing {
        galley
    } else {
        let chars: Vec<char> = format!("{text}   ***   ").chars().collect();
        let step = (ui.input(|i| i.time) / STEP_SECS) as usize % chars.len();
        let rotated: String = chars[step..].iter().chain(&chars[..step]).collect();
        if !ui.input(|i| i.viewport().minimized.unwrap_or(false)) {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(STEP_SECS));
        }
        painter.layout_no_wrap(rotated, font, color)
    };
    let y = rect.center().y - shown.size().y / 2.0;
    painter.galley(pos2(rect.left(), y), shown, color);
    response
}

// --- Child windows --------------------------------------------------------------

fn child_ui(ui: &mut egui::Ui, state: &StateRef, layout: &LayoutRef, win: Win) {
    diag::child_pass(ui.ctx(), win);
    if ui.input(|i| i.viewport().close_requested()) {
        // Alt+F4 on a child closes only that window.
        chrome::close_child(ui.ctx(), layout, win);
        return;
    }
    let frame = chrome::window_frame(ui, layout, win);
    if frame.close {
        chrome::close_child(ui.ctx(), layout, win);
    }
    let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(frame.content));
    match win {
        Win::Playlist => playlist_content(&mut content_ui, state, layout),
        Win::Eq => eq_content(&mut content_ui, state),
        Win::Library => library_view::content(&mut content_ui, state, layout),
        Win::Player => unreachable!(),
    }
    window_input(ui, state, win);
    if win.resizable() {
        chrome::resize_edges(ui, layout, win);
    }
}

/// The equalizer window (SPEC section 5): ON, presets, preamp and ten bands.
fn eq_content(ui: &mut egui::Ui, state: &StateRef) {
    let ctx = ui.ctx().clone();
    let naming_id = egui::Id::unique("lama-eq-naming");
    let mut naming: Option<String> = ui.data(|d| d.get_temp(naming_id));
    let mut s = state.lock().unwrap();
    let before = s.eq.clone();
    let built_in = eq::built_in_presets();

    // Top row: ON, presets, save, delete (or the name of a new preset).
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if icons::classic_button(
            ui,
            vec2(34.0, 20.0),
            Face::Text("ON"),
            lang::t().eq,
            Some(s.eq.enabled),
        )
        .on_hover_text(lang::t().eq_hint)
        .clicked()
        {
            s.eq.enabled = !s.eq.enabled;
        }
        if let Some(name) = naming.as_mut() {
            let edit = ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text(lang::t().preset_name)
                    .desired_width(160.0),
            );
            edit.request_focus();
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            let ok = ui.button("OK").clicked() || enter;
            let cancel =
                ui.button(lang::t().cancel).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            if ok && !name.trim().is_empty() {
                let mut name = name.trim().to_owned();
                // Neither language may show two presets of the same name.
                let taken = |p: &Preset| Lang::ALL.iter().any(|l| l.preset(&p.name) == name);
                if built_in.iter().any(taken) {
                    name = lang::my_preset(&name);
                }
                let preset = Preset {
                    name: name.clone(),
                    preamp_db: s.eq.preamp_db,
                    bands_db: s.eq.bands_db,
                };
                match s.eq_presets.iter_mut().find(|p| p.name == name) {
                    Some(p) => *p = preset,
                    None => s.eq_presets.push(preset),
                }
                s.eq_preset = Some(name);
                naming = None;
            } else if cancel {
                naming = None;
            }
        } else {
            let name = s.eq_preset.as_deref();
            let shown = name.map_or(lang::t().own_settings, |n| lang::current().preset(n));
            let shown = shown.to_owned();
            let mut chosen: Option<Preset> = None;
            egui::ComboBox::from_id_salt("lama-eq-presets")
                .selected_text(shown)
                .width(150.0)
                .show_ui(ui, |ui| {
                    for p in built_in.iter().chain(s.eq_presets.iter()) {
                        let on = s.eq_preset.as_deref() == Some(&p.name);
                        let shown = lang::current().preset(&p.name);
                        if ui.selectable_label(on, shown).clicked() {
                            chosen = Some(p.clone());
                        }
                    }
                });
            if let Some(p) = chosen {
                s.eq.preamp_db = p.preamp_db;
                s.eq.bands_db = p.bands_db;
                s.eq.enabled = true;
                s.eq_preset = Some(p.name);
            }
            if ui
                .button(lang::t().save_preset)
                .on_hover_text(lang::t().save_preset_hint)
                .clicked()
            {
                naming = Some(
                    s.eq_preset
                        .as_deref()
                        .map(|n| lang::current().preset(n).to_owned())
                        .unwrap_or_default(),
                );
            }
            let custom = s
                .eq_preset
                .as_ref()
                .and_then(|n| s.eq_presets.iter().position(|p| &p.name == n));
            if ui
                .add_enabled(custom.is_some(), egui::Button::new(lang::t().delete))
                .on_hover_text(lang::t().delete_preset_hint)
                .clicked()
                && let Some(i) = custom
            {
                s.eq_presets.remove(i);
                s.eq_preset = None;
            }
        }
    });

    // Sliders: preamp, then the ten bands. Double click: back to 0 dB.
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = 50.0;
        ui.spacing_mut().item_spacing.x = 0.0;
        let column_w = (ui.available_width() / 11.0).floor();
        let slider = |ui: &mut egui::Ui, value: &mut f32, label: &str, hint: &str| -> bool {
            let mut changed = false;
            ui.allocate_ui_with_layout(
                vec2(column_w, 66.0),
                Layout::top_down(Align::Center),
                |ui| {
                    let resp = ui
                        .add(
                            egui::Slider::new(value, -eq::MAX_DB..=eq::MAX_DB)
                                .vertical()
                                .show_value(false)
                                .step_by(0.5),
                        )
                        .on_hover_text(lang::eq_slider(hint, *value));
                    if resp.double_clicked() {
                        *value = 0.0;
                        changed = true;
                    }
                    changed |= resp.changed();
                    ui.label(RichText::new(label).size(10.0).color(GREEN));
                },
            );
            changed
        };
        let mut moved = slider(ui, &mut s.eq.preamp_db, "pre", lang::t().preamp);
        for (value, label) in s.eq.bands_db.iter_mut().zip(eq::BAND_LABELS) {
            moved |= slider(ui, value, label, &format!("{label} Hz"));
        }
        if moved {
            s.eq_preset = None;
            s.eq.enabled = true;
        }
    });

    let changed = s.eq != before;
    drop(s);
    ui.data_mut(|d| {
        if let Some(n) = naming {
            d.insert_temp(naming_id, n);
        } else {
            d.remove::<String>(naming_id);
        }
    });
    if changed {
        push_action(&ctx, state, Action::EqChanged);
    }
}

/// Selected playlist entries (by id, so they survive moves and removals).
#[derive(Default)]
pub struct PlaylistSelection {
    pub ids: HashSet<EntryId>,
    /// Where a Shift+click range starts.
    pub anchor: Option<EntryId>,
}

/// The field of "Dodaj adres…" in place of the strip. Returns what is typed
/// while it stays open.
fn address_field(
    ui: &mut egui::Ui,
    strip: Rect,
    mut typed: String,
    actions: &mut Vec<Action>,
) -> Option<String> {
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip.shrink2(vec2(0.0, 1.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    let ui = &mut row;
    ui.add_space(14.0); // the resize grip
    let cancel = ui.button(lang::t().cancel).clicked();
    let address = playlist::typed_address(&typed);
    let ok = ui.add_enabled(address.is_some(), egui::Button::new("OK"));
    // Green once it is an address.
    let color = if address.is_some() { GREEN } else { CURRENT };
    let edit = ui.add(
        egui::TextEdit::singleline(&mut typed)
            .hint_text(lang::t().address_hint)
            .text_color(color)
            .desired_width(ui.available_width()),
    );
    edit.request_focus();
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    if (ok.clicked() || enter)
        && let Some(address) = playlist::typed_address(&typed)
    {
        actions.push(Action::Add(vec![address], false));
        return None;
    }
    (!cancel && !escape).then_some(typed)
}

/// "Lista" and, next to it, a message or how much is in the queue.
fn playlist_strip(ui: &mut egui::Ui, strip: Rect, s: &mut State, actions: &mut Vec<Action>) {
    if let Some(typed) = s.typed_address.take() {
        s.typed_address = address_field(ui, strip, typed, actions);
        return;
    }
    if s.queue_summary.0 != s.queue_version {
        s.queue_summary = (s.queue_version, queue_summary(s.queue.entries()));
    }
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip.shrink2(vec2(0.0, 1.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let button = icons::classic_button(
        &mut row,
        vec2(48.0, 18.0),
        Face::Text(lang::t().list),
        lang::t().list,
        None,
    )
    .on_hover_text(lang::t().list_hint);
    egui::Popup::menu(&button).show(|ui| {
        if let Some(r) = playlists::list_menu(ui, &s.playlists, s.queue.is_empty()) {
            actions.push(Action::Playlist(r));
        }
    });
    let (text, color) = match s.current_note(ui.ctx()) {
        Some(n) => (n.text.clone(), if n.error { ERROR } else { GREEN }),
        None => (s.queue_summary.1.clone(), theme::GRIP),
    };
    // Clear of the resize grip.
    let place = Rect::from_min_max(
        pos2(button.rect.right() + 6.0, strip.top()),
        pos2(strip.right() - 14.0, strip.bottom()),
    );
    ui.painter().with_clip_rect(place).text(
        place.left_center(),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(11.0),
        color,
    );
}

fn playlist_content(ui: &mut egui::Ui, state: &StateRef, layout: &LayoutRef) {
    const ROW_H: f32 = 17.0;
    let ctx = ui.ctx().clone();
    // Left button held on a row: the selection is being dragged.
    let drag_id = egui::Id::unique("lama-playlist-drag");
    let mut actions = Vec::new();
    let mut s = state.lock().unwrap();
    let n = s.queue.len();
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
    let (released, down) = ui.input(|i| (i.pointer.any_released(), i.pointer.any_down()));
    let mut dragging: bool = ui.data(|d| d.get_temp(drag_id)).unwrap_or(false) && n > 0;
    if dragging && !down && !released {
        // The release went elsewhere: no drag any more.
        ui.data_mut(|d| d.remove::<bool>(drag_id));
        dragging = false;
    }
    // Insertion slot under the pointer (0..=n) and where to draw its line.
    let mut slot: Option<(usize, f32)> = None;
    // Row clicked (index, with which modifiers handled below).
    let mut clicked: Option<usize> = None;

    // Ctrl+A: everything; Delete: remove the selection.
    if !ctx.text_edit_focused() {
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
            let all = s.queue.entries().iter().map(|e| e.id).collect();
            s.playlist_sel.ids = all;
        }
        if ui.input(|i| i.key_pressed(Key::Delete)) && !s.playlist_sel.ids.is_empty() {
            actions.push(Action::RemoveMany(
                s.playlist_sel.ids.iter().copied().collect(),
            ));
        }
        let (open, save) = ui.input(|i| {
            let ctrl = i.modifiers.command;
            (ctrl && i.key_pressed(Key::O), ctrl && i.key_pressed(Key::S))
        });
        if open {
            let r = playlists::Request::Open { append: false };
            actions.push(Action::Playlist(r));
        }
        if save && n > 0 {
            actions.push(Action::Playlist(playlists::Request::Save));
        }
    }

    // The bottom strip: "Lista", the summary, the resize grip.
    const STRIP_H: f32 = 22.0;
    let mut area = ui.max_rect();
    let mut strip = area;
    area.max.y -= STRIP_H;
    strip.min.y = area.max.y;
    playlist_strip(ui, strip, &mut s, &mut actions);
    let recent = s.playlists.clone();
    let mut list_ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
    let mut last_row_bottom = area.top();
    // Top of row 0 in window coordinates (it may be scrolled away).
    let mut row0 = area.top();
    let selected_count = s.playlist_sel.ids.len();
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        &mut list_ui,
        ROW_H,
        n,
        |ui, range| {
            // Near the top or bottom edge while dragging: scroll along.
            if dragging && let Some(p) = pointer {
                let clip = ui.clip_rect();
                if p.y < clip.top() + 16.0 {
                    ui.scroll_with_delta(vec2(0.0, ROW_H / 3.0));
                    ctx.request_repaint();
                } else if p.y > clip.bottom() - 16.0 {
                    ui.scroll_with_delta(vec2(0.0, -ROW_H / 3.0));
                    ctx.request_repaint();
                }
            }
            if let Some(first) = range.clone().next() {
                row0 = ui.cursor().top() - first as f32 * ROW_H;
            }
            for i in range {
                let e = &s.queue.entries()[i];
                let selected = s.playlist_sel.ids.contains(&e.id);
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), ROW_H),
                    Sense::click_and_drag(),
                );
                last_row_bottom = rect.bottom();
                if resp.drag_started() {
                    ui.data_mut(|d| d.insert_temp(drag_id, true));
                    if !selected {
                        // Dragging an unselected row moves just that row.
                        clicked = Some(i);
                    }
                }
                if dragging
                    && let Some(p) = pointer
                    && p.y >= rect.top()
                    && p.y < rect.bottom()
                {
                    slot = Some(if p.y < rect.center().y {
                        (i, rect.top())
                    } else {
                        (i + 1, rect.bottom())
                    });
                }

                let color = if e.unavailable {
                    UNAVAILABLE
                } else if s.queue.current() == Some(i) {
                    CURRENT
                } else {
                    GREEN
                };
                let painter = ui.painter();
                if selected || (!dragging && resp.hovered()) {
                    painter.rect_filled(rect, CornerRadius::ZERO, SELECTION);
                }
                let font = FontId::proportional(13.0);
                let right = e.duration.map(mmss).unwrap_or_default();
                let right_w = if right.is_empty() { 0.0 } else { 40.0 };
                painter.text(
                    pos2(rect.right() - 2.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    &right,
                    FontId::monospace(12.0),
                    color,
                );
                let text_rect = Rect::from_min_max(
                    rect.min + vec2(2.0, 0.0),
                    pos2(rect.right() - right_w, rect.bottom()),
                );
                let galley = painter.layout_no_wrap(
                    format!("{}. {}", i + 1, e.display_title()),
                    font,
                    color,
                );
                painter.with_clip_rect(text_rect).galley(
                    pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0),
                    galley,
                    color,
                );
                if resp.clicked() {
                    clicked = Some(i);
                }
                // Playing takes a double click, so a worn mouse that drops a
                // drag never starts a track by accident.
                if resp.double_clicked() {
                    actions.push(Action::Play(i));
                }
                if resp.secondary_clicked() && !selected {
                    clicked = Some(i);
                }
                let id = e.id;
                resp.context_menu(|ui| {
                    let label = if selected && selected_count > 1 {
                        lang::remove_selected(selected_count)
                    } else {
                        lang::t().remove_from_queue.to_owned()
                    };
                    if ui.button(label).clicked() {
                        actions.push(if selected {
                            Action::RemoveMany(Vec::new())
                        } else {
                            Action::RemoveMany(vec![id])
                        });
                        ui.close();
                    }
                    if let Some(file) = playlists::add_menu(ui, &recent) {
                        let pick = |e: &&Entry| {
                            if selected {
                                s.playlist_sel.ids.contains(&e.id)
                            } else {
                                e.id == id
                            }
                        };
                        let picked = s.queue.entries().iter().filter(pick).cloned().collect();
                        actions.push(Action::Playlist(playlists::Request::Add(picked, file)));
                    }
                    // Not remote files, whose length is known.
                    let station = |e: &&Entry| {
                        let song = || e.path.to_str().and_then(suno::song).is_some();
                        is_address(&e.path) && e.duration.is_none() && !song()
                    };
                    if station(&e) && ui.button(lang::t().add_to_radio).clicked() {
                        let pick = |e: &&Entry| {
                            e.id == id || (selected && s.playlist_sel.ids.contains(&e.id))
                        };
                        let picked = s.queue.entries().iter().filter(pick).filter(station);
                        actions.push(Action::AddStations(picked.cloned().collect()));
                        ui.close();
                    }
                    if let Some(address) = e.path.to_str()
                        && suno::song(address).is_some()
                        && ui.button(lang::t().open_in_suno).clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(address));
                        ui.close();
                    }
                    if ui.button(lang::t().clear_queue).clicked() {
                        actions.push(Action::Clear);
                        ui.close();
                    }
                });
            }
        },
    );
    // The free space below the rows has the menu of the whole list.
    let free = Rect::from_min_max(pos2(area.left(), last_row_bottom), area.max);
    if free.height() > 4.0 {
        ui.interact(free, egui::Id::unique("lama-playlist-free"), Sense::click())
            .context_menu(|ui| {
                if let Some(r) = playlists::list_menu(ui, &recent, n == 0) {
                    actions.push(Action::Playlist(r));
                }
            });
    }
    // "Remove the selection" from the menu: fill in the ids now.
    for a in &mut actions {
        if let Action::RemoveMany(ids) = a
            && ids.is_empty()
        {
            *ids = s.playlist_sel.ids.iter().copied().collect();
        }
    }

    // Selection: click = this one, Ctrl = toggle, Shift = range from the anchor.
    if let Some(i) = clicked {
        let (ctrl, shift) = chrome::ctrl_shift(ui);
        let entries = s.queue.entries();
        let id = entries[i].id;
        let anchor = s
            .playlist_sel
            .anchor
            .and_then(|a| entries.iter().position(|e| e.id == a));
        if ctrl && !dragging {
            if !s.playlist_sel.ids.remove(&id) {
                s.playlist_sel.ids.insert(id);
            }
            s.playlist_sel.anchor = Some(id);
        } else if shift && let Some(a) = anchor {
            let (lo, hi) = (a.min(i), a.max(i));
            s.playlist_sel.ids = entries[lo..=hi].iter().map(|e| e.id).collect();
        } else {
            s.playlist_sel.ids = HashSet::from([id]);
            s.playlist_sel.anchor = Some(id);
        }
    }

    if dragging {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        // Below the last row: to the end.
        if slot.is_none()
            && let Some(p) = pointer
            && area.contains(p)
            && p.y >= last_row_bottom
        {
            slot = Some((n, last_row_bottom));
        }
        if let Some((_, y)) = slot {
            ui.painter()
                .hline(area.x_range(), y, egui::Stroke::new(2.0, GREEN));
        }
        if released {
            ui.data_mut(|d| d.remove::<bool>(drag_id));
            if let Some((to_slot, _)) = slot {
                let ids = s.playlist_sel.ids.iter().copied().collect();
                actions.push(Action::MoveBlock(ids, to_slot));
            }
        }
    }
    // Tracks dragged from the library: show where they would land.
    let origin = layout.lock().unwrap().rect(Win::Playlist).min.to_vec2();
    let geom = PlaylistGeom {
        list: area.translate(origin),
        row0: row0 + origin.y,
        row_h: ROW_H,
        len: n,
    };
    s.playlist_geom = Some(geom);
    if s.library_ui.drag.is_some()
        && let Some(cursor) = chrome::cursor_points(&ctx)
        && let Some((_, y)) = geom.slot(cursor)
    {
        ui.painter()
            .hline(area.x_range(), y - origin.y, egui::Stroke::new(2.0, GREEN));
    }
    if n == 0 {
        ui.label(RichText::new(lang::t().queue_empty).color(UNAVAILABLE));
    }
    drop(s);
    for a in actions {
        push_action(&ctx, state, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_summary_counts_known_lengths() {
        let e = |secs: Option<u64>| {
            let mut e = Entry::new("a.mp3");
            e.duration = secs.map(Duration::from_secs);
            e
        };
        assert_eq!(queue_summary(&[]), "0 utworów");
        assert_eq!(queue_summary(&[e(None)]), "1 utwór");
        assert_eq!(queue_summary(&[e(Some(65)), e(None)]), "2 utwory, 1:05+");
        let long = [e(Some(3600)), e(Some(1859))];
        assert_eq!(queue_summary(&long), "2 utwory, 1:30:59");
    }

    #[test]
    fn vanished_files_are_skipped_and_greyed_out() {
        let state: StateRef = Arc::new(Mutex::new(State::new()));
        let mut ids = Vec::new();
        {
            let q = &mut state.lock().unwrap().queue;
            q.push([Entry::new("C:/a.mp3")]);
            q.push((0..300).map(|i| Entry::new(format!("E:/{i}.mp3"))));
            q.push([Entry::new("C:/b.mp3")]);
            ids.extend(q.entries().iter().map(|e| e.id));
        }
        let on_c = |p: &Path| p.starts_with("C:/");
        let (next, skipped) = next_track(&state, ids[0], on_c);
        assert_eq!(next.map(|n| n.0), Some(ids[301]));
        assert_eq!(skipped, 300);
        let greyed = |s: &State| s.queue.entries().iter().filter(|e| e.unavailable).count();
        assert_eq!(greyed(&state.lock().unwrap()), 300);
        // Everything is gone: it ends, also with repeat on.
        for repeat in [Repeat::One, Repeat::All] {
            state.lock().unwrap().queue.repeat = repeat;
            let (next, _) = next_track(&state, ids[301], |_| false);
            assert_eq!(next, None);
        }
        assert_eq!(greyed(&state.lock().unwrap()), 302);
    }

    #[test]
    fn pasted_addresses_are_added_but_not_played() {
        let state: StateRef = Arc::new(Mutex::new(State::new()));
        for text in ["https://a.pl/x\n", "ala ma kota"] {
            let input = egui::RawInput {
                events: vec![egui::Event::Paste(text.into())],
                ..Default::default()
            };
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(input, |ui| window_input(ui, &state, Win::Eq));
            out.textures_delta.clear();
        }
        let actions = std::mem::take(&mut state.lock().unwrap().actions);
        let added: Vec<_> = actions
            .into_iter()
            .filter_map(|a| match a {
                Action::Add(paths, play) => Some((paths, play)),
                _ => None,
            })
            .collect();
        assert_eq!(added, [(vec![PathBuf::from("https://a.pl/x")], false)]);
    }

    #[test]
    fn addresses_dropped_on_the_radio_become_stations() {
        let dir = std::env::temp_dir().join(format!("lama-radio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (list, music) = (dir.join("stacje.m3u8"), dir.join("muzyka.m3u8"));
        let text = "#EXTM3U\n#EXTINF:-1,Radio Żółw\nhttp://b.pl/x\nD:\\a.mp3\n";
        std::fs::write(&list, text).unwrap();
        std::fs::write(&music, "D:\\a.mp3\n").unwrap();
        let link = PathBuf::from("https://a.pl/x");
        let what = vec![link.clone(), list.clone(), music.clone(), dir.clone()];

        let mut s = State::new();
        let names = |entries: &[Entry]| entries.iter().map(Entry::display_title).collect();
        let mut dropped = |win, radio, settings| {
            s.library_ui.radio = radio;
            s.library_ui.settings = settings;
            take_drop(&mut s, win, what.clone());
            let (mut stations, mut queue, mut folders) = (Vec::<String>::new(), vec![], vec![]);
            for a in std::mem::take(&mut s.actions) {
                match a {
                    Action::AddStations(e) => stations = names(&e),
                    Action::Add(p, _) => queue = p,
                    Action::LibraryAddFolders(p) => folders = p,
                    a => panic!("{a:?}"),
                }
            }
            (stations, queue, folders)
        };
        let radio: Vec<String> = vec!["a.pl/x".into(), "Radio Żółw".into()];
        assert_eq!(
            dropped(Win::Library, true, false),
            (radio, vec![music.clone()], vec![dir.clone()])
        );
        // Another tab, or another window: the queue.
        let queue = vec![link, list, music];
        for (win, radio, settings) in [
            (Win::Library, false, false),
            (Win::Library, true, true),
            (Win::Playlist, true, false),
        ] {
            let (stations, files, _) = dropped(win, radio, settings);
            assert_eq!(stations, [""; 0]);
            assert_eq!(files[..3], queue);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_dropped_playlist_gives_its_tracks() {
        let dir = std::env::temp_dir().join(format!("lama-expand-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("album")).unwrap();
        for f in ["album/b.mp3", "album/a.mp3", "album/list.m3u8"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let list = dir.join("moja.m3u8");
        let text = "x.mp3\nrtsp://example.com/radio\nhttp://example.com/radio\ny.mp3\n";
        std::fs::write(&list, text).unwrap();
        // In a folder playlists are skipped: its tracks are already there.
        let (link, pls) = (dir.join("Radio.URL"), dir.join("stacja.pls"));
        let text = "[InternetShortcut]\r\nURL=https://example.com/link\r\n";
        std::fs::write(&link, text).unwrap();
        std::fs::write(&pls, "[playlist]\nFile1=http://example.com/pls\n").unwrap();
        let got = expand(&[dir.join("album"), list, link, pls]);
        let names: Vec<_> = got.entries.iter().map(Entry::fallback_title).collect();
        let links = ["example.com/link", "example.com/pls"];
        assert_eq!(names[..5], ["a", "b", "x", "example.com/radio", "y"]);
        assert_eq!(names[5..], links);
        assert_eq!(got.skipped_urls, 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
