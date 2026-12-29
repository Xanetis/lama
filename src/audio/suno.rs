// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Songs behind Suno links (NOTES, "v1.2"). Suno's own embedded player runs
//! in a browser window that is never shown and plays far too softly to be
//! heard. Windows hands over the sound of that browser alone; scaled back up
//! it goes the way of internet radio: through the equalizer to the speakers.
//!
//! The sound only passes through. It is never written to a file, nothing is
//! decrypted here, and the browser runs in private mode, so it keeps nothing
//! either.
//!
//! One thread (`lama-suno`) owns the browser and serves one song at a time;
//! it goes away some seconds after the last one.

use std::path::Path;

/// What a Suno link leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Song {
    Id(String),
    /// "suno.com/s/…": only the site knows which song it is.
    Short(String),
}

fn is_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// The song a link names, if it is a Suno link to one.
pub fn song(address: &str) -> Option<Song> {
    let (scheme, rest) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next()?.to_ascii_lowercase();
    if !matches!(host.as_str(), "suno.com" | "www.suno.com" | "app.suno.ai") {
        return None;
    }
    let (kind, name) = (parts.next()?, parts.next()?);
    match kind {
        "song" | "embed" if is_id(name) => Some(Song::Id(name.to_ascii_lowercase())),
        "s" if name.bytes().all(|b| b.is_ascii_alphanumeric()) => Some(Song::Short(name.into())),
        _ => None,
    }
}

/// The id in a queue entry's address, when it says it.
pub fn id_of(path: &Path) -> Option<String> {
    match song(path.to_str()?)? {
        Song::Id(id) => Some(id),
        Song::Short(_) => None,
    }
}

/// The id Suno writes into the comment of the files it hands out:
/// "made with suno; created=…; id=…".
pub fn id_in_comment(comment: &str) -> Option<String> {
    let mut parts = comment.split(';').map(str::trim);
    if !parts.next()?.eq_ignore_ascii_case("made with suno") {
        return None;
    }
    let id = parts.find_map(|p| p.strip_prefix("id="))?;
    is_id(id).then(|| id.to_ascii_lowercase())
}

/// Title and artist from the page's name: "Song by Somebody | Suno".
fn names(page: &str) -> (Option<String>, Option<String>) {
    let some = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    let name = page.trim().strip_suffix("| Suno").unwrap_or(page).trim();
    match name.rsplit_once(" by ") {
        Some((title, artist)) => (some(title), some(artist)),
        None => (some(name).filter(|n| n != "Suno"), None),
    }
}

#[cfg(windows)]
pub(super) use host::{FILL, REFILL, play};

#[cfg(windows)]
mod host {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::mem::ManuallyDrop;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use serde::Deserialize;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        AddScriptToExecuteOnDocumentCreatedCompletedHandler as ScriptAdded, CoTaskMemPWSTR,
        CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
        NavigationCompletedEventHandler, NavigationStartingEventHandler,
        NewWindowRequestedEventHandler, WebMessageReceivedEventHandler,
    };
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HRESULT, HSTRING, Interface, PCWSTR, PWSTR, Ref, Result, implement, w};

    use super::super::decode::{Converter, OutFormat, TrackInfo};
    use super::super::remote::{Item, Link, Problem};
    use super::{Song, names, song};
    use crate::log;

    /// The browser plays this much softer (-80 dB): nobody hears it, and the
    /// 32-bit float samples lose nothing that matters (measured: noise 103 dB
    /// below the music).
    const GAIN: f32 = 0.0001;
    /// In store before the first sound. The song arrives in real time, so
    /// this is also what is kept from then on.
    pub const FILL: Duration = Duration::from_millis(500);
    /// The same after the store ran empty.
    pub const REFILL: Duration = Duration::from_millis(1000);
    /// Nobody takes the sound (Lama is paused): the browser pauses too...
    const FULL: Duration = Duration::from_millis(2500);
    /// ...until this little is left.
    const LOW: Duration = Duration::from_millis(1500);
    /// A page that has not begun to play by then will not.
    const PATIENCE: Duration = Duration::from_secs(30);
    /// A song that stops for this long has lost its connection.
    const LOST: Duration = Duration::from_secs(60);
    /// A song may begin with silence; sound is not waited for any longer.
    const SILENT_START: Duration = Duration::from_millis(500);
    /// What is still under way when the page says the song is over.
    const TAIL: Duration = Duration::from_millis(300);
    /// The browser is kept this long for the next song.
    const KEEP: Duration = Duration::from_secs(20);
    const NAP_MS: u32 = 10;
    /// What Windows is asked for.
    const RATE: u32 = 48_000;

    const SCRIPT: &str = include_str!("suno.js");

    struct Wish {
        song: Song,
        start: Duration,
        out: OutFormat,
        link: Arc<Link>,
    }

    static HOST: Mutex<Option<Sender<Wish>>> = Mutex::new(None);

    /// Plays `song` from `start` into `link`, instead of whatever was played
    /// before.
    pub fn play(song: Song, start: Duration, out: OutFormat, link: Arc<Link>) {
        let mut wish = Wish {
            song,
            start,
            out,
            link,
        };
        let mut host = HOST.lock().unwrap();
        if let Some(tx) = &*host {
            match tx.send(wish) {
                Ok(()) => return,
                Err(mpsc::SendError(back)) => wish = back,
            }
        }
        let (tx, rx) = mpsc::channel();
        let link = wish.link.clone();
        let _ = tx.send(wish);
        let spawned = thread::Builder::new()
            .name("lama-suno".into())
            .spawn(move || run(&rx));
        if spawned.is_ok() {
            *host = Some(tx);
        } else {
            link.finish(Err(Problem::NoPlayer));
        }
    }

    fn run(rx: &Receiver<Wish>) {
        // SAFETY: COM for this thread, for as long as it lives.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        match Browser::new() {
            Ok(mut b) => {
                let mut idle = Instant::now();
                loop {
                    b.pump();
                    if let Some(wish) = rx.try_iter().last() {
                        b.begin(wish);
                    }
                    b.work();
                    if b.now.is_some() {
                        idle = Instant::now();
                    } else if idle.elapsed() > KEEP {
                        // Under the lock nobody can be sending just now.
                        let mut host = HOST.lock().unwrap();
                        if let Ok(wish) = rx.try_recv() {
                            drop(host);
                            b.begin(wish);
                            continue;
                        }
                        *host = None;
                        return;
                    }
                }
            }
            Err(e) => {
                log::line(&format!("no browser for Suno: {e}"));
                let mut host = HOST.lock().unwrap();
                for wish in rx.try_iter() {
                    wish.link.finish(Err(Problem::NoPlayer));
                }
                *host = None;
            }
        }
    }

    /// What the page says (suno.js).
    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Said {
        n: u64,
        is: String,
        page: String,
        title: String,
        artist: String,
        duration: f64,
        why: String,
    }

    enum Event {
        Page(Said),
        /// This loading (a number of the browser's) goes to this address.
        Leads(u64, String),
        /// The page is there (HTTP status), or it is not.
        Loaded(u64, std::result::Result<i32, i32>),
    }

    type Events = Rc<RefCell<VecDeque<Event>>>;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Flow {
        /// The browser is silent: nothing of it is meant for us.
        Shut,
        /// The page has started to play, the sound is on its way.
        Coming,
        Open,
        /// The page has stopped, the last sound is on its way.
        Closing,
    }

    /// The song being played.
    struct Now {
        wish: Wish,
        number: u64,
        /// The song; of a short link once the site has told.
        id: Option<String>,
        /// The loading of its page.
        loading: Option<u64>,
        flow: Flow,
        /// Since when `flow` is what it is.
        since: Instant,
        /// The page was told to pause because the store is full.
        held: bool,
        over: bool,
        begun: bool,
        converter: Converter,
    }

    struct Browser {
        window: HWND,
        controller: ICoreWebView2Controller,
        web: ICoreWebView2,
        events: Events,
        /// Song on the page now, once it is loaded.
        page: Option<String>,
        number: u64,
        capture: Option<Capture>,
        now: Option<Now>,
    }

    impl Drop for Browser {
        fn drop(&mut self) {
            self.capture = None;
            // SAFETY: both were made on this thread and are not used again.
            unsafe {
                let _ = self.controller.Close();
                let _ = DestroyWindow(self.window);
            }
        }
    }

    unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: passes on what Windows sent.
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    fn com(e: webview2_com::Error) -> windows::core::Error {
        match e {
            webview2_com::Error::WindowsError(e) => e,
            other => {
                windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("{other:?}"))
            }
        }
    }

    /// Text WebView2 hands over, freed after copying.
    fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
        let mut s = PWSTR::null();
        get(&mut s)?;
        Ok(CoTaskMemPWSTR::from(s).to_string())
    }

    impl Browser {
        fn new() -> Result<Self> {
            let folder = crate::persist::data_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("suno");
            // SAFETY: plain Win32 and COM calls on the thread that will use
            // the results; every pointer outlives its call.
            unsafe {
                let module = GetModuleHandleW(None)?;
                // Registering it again (a second browser) fails: harmless.
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: module.into(),
                    lpszClassName: w!("LamaSuno"),
                    ..Default::default()
                });
                let window = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("LamaSuno"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    320,
                    120,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )?;
                let made = Self::in_window(window, &HSTRING::from(folder.as_os_str()));
                if made.is_err() {
                    let _ = DestroyWindow(window);
                }
                made
            }
        }

        unsafe fn in_window(window: HWND, folder: &HSTRING) -> Result<Self> {
            let options = CoreWebView2EnvironmentOptions::default();
            // SAFETY: not shared yet. Without the feature named here the
            // browser would answer the media keys and show up in Windows'
            // media overlay next to Lama.
            unsafe {
                options.set_additional_browser_arguments(
                    "--autoplay-policy=no-user-gesture-required \
                     --disable-features=HardwareMediaKeyHandling --disable-gpu"
                        .into(),
                );
            }
            let options: ICoreWebView2EnvironmentOptions = options.into();
            let folder = folder.clone();
            let (tx, rx) = mpsc::channel();
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(move |done| unsafe {
                    CreateCoreWebView2EnvironmentWithOptions(
                        PCWSTR::null(),
                        &folder,
                        &options,
                        &done,
                    )
                    .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |e, made| {
                    e?;
                    let _ = tx.send(made);
                    Ok(())
                }),
            )
            .map_err(com)?;
            let nothing = || windows::core::Error::from(windows::Win32::Foundation::E_POINTER);
            let environment = rx.try_recv().ok().flatten().ok_or_else(nothing)?;
            let environment: ICoreWebView2Environment10 = environment.cast()?;

            let (tx, rx) = mpsc::channel();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |done| unsafe {
                    let make = || {
                        let private = environment.CreateCoreWebView2ControllerOptions()?;
                        private.SetIsInPrivateModeEnabled(true)?;
                        environment.CreateCoreWebView2ControllerWithOptions(window, &private, &done)
                    };
                    make().map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |e, made| {
                    e?;
                    let _ = tx.send(made);
                    Ok(())
                }),
            )
            .map_err(com)?;
            let controller = rx.try_recv().ok().flatten().ok_or_else(nothing)?;

            let events = Events::default();
            // SAFETY: as in `new`.
            unsafe {
                controller.SetBounds(RECT {
                    left: 0,
                    top: 0,
                    right: 320,
                    bottom: 120,
                })?;
                // The window is hidden; a page that knows it is hidden is
                // not allowed to start playing.
                controller.SetIsVisible(true)?;
                let web = controller.CoreWebView2()?;
                let script = HSTRING::from(SCRIPT.replace("GAIN", &GAIN.to_string()));
                let adding = web.clone();
                ScriptAdded::wait_for_async_operation(
                    Box::new(move |done| {
                        adding
                            .AddScriptToExecuteOnDocumentCreated(&script, &done)
                            .map_err(webview2_com::Error::WindowsError)
                    }),
                    Box::new(|e, _| e),
                )
                .map_err(com)?;
                listen(&web, &events)?;
                let mut pid = 0;
                web.BrowserProcessId(&mut pid)?;
                Ok(Self {
                    window,
                    controller,
                    web,
                    events,
                    page: None,
                    number: 0,
                    capture: Some(Capture::start(pid)?),
                    now: None,
                })
            }
        }

        /// Waits a moment for messages and handles them.
        fn pump(&self) {
            // SAFETY: the usual message loop.
            unsafe {
                MsgWaitForMultipleObjects(None, false, NAP_MS, QS_ALLINPUT);
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }

        fn script(&self, code: &str) {
            let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
            // SAFETY: the text outlives the call.
            let _ = unsafe { self.web.ExecuteScript(&HSTRING::from(code), &done) };
        }

        fn go_to(&mut self, address: &str) {
            self.page = None;
            // SAFETY: the text outlives the call.
            let gone = unsafe { self.web.Navigate(&HSTRING::from(address)) };
            if gone.is_err() {
                self.end(Err(Problem::NoPlayer));
            }
        }

        fn begin(&mut self, wish: Wish) {
            self.number += 1;
            let (number, start) = (self.number, wish.start.as_secs_f64());
            let id = match &wish.song {
                Song::Id(id) => Some(id.clone()),
                Song::Short(_) => None,
            };
            let there = id.is_some() && self.page == id;
            let address = match &wish.song {
                Song::Id(id) => embedded(id, number, start),
                Song::Short(name) => format!("https://suno.com/s/{name}"),
            };
            self.now = Some(Now {
                converter: Converter::new(RATE, wish.out),
                wish,
                number,
                id,
                loading: None,
                flow: Flow::Shut,
                since: Instant::now(),
                held: false,
                over: false,
                begun: false,
            });
            if there {
                self.script(&format!("lama.go({number},{start:.3})"));
            } else {
                self.go_to(&address);
            }
        }

        /// The song is over, or there is none.
        fn end(&mut self, how: std::result::Result<(), Problem>) {
            if let Some(now) = self.now.take() {
                now.wish.link.finish(how);
            }
            if how.is_err() {
                self.page = None;
            }
        }

        fn work(&mut self) {
            // Taken out first: handling one may cause another.
            let events: Vec<Event> = self.events.borrow_mut().drain(..).collect();
            for e in events {
                self.heed(e);
            }
            self.pass_on();
            let Some(now) = &mut self.now else {
                return;
            };
            if now.wish.link.is_cancelled() {
                self.now = None;
                self.script("window.lama && lama.hold()");
                return;
            }
            let quiet = now.since.elapsed();
            if now.flow == Flow::Shut && !now.held {
                if now.over {
                    return self.end(Ok(()));
                }
                if !now.begun && quiet > PATIENCE {
                    return self.end(Err(Problem::NoAnswer));
                }
                if now.begun && quiet > LOST {
                    return self.end(Err(Problem::Lost));
                }
            }
            let stored = now.wish.link.stored(now.wish.out);
            if !now.held && now.flow == Flow::Open && stored > FULL {
                now.held = true;
                now.turn(Flow::Closing);
                self.script("lama.hold()");
            } else if now.held && stored < LOW {
                now.held = false;
                now.since = Instant::now();
                self.script("lama.on()");
            }
        }

        fn heed(&mut self, e: Event) {
            let Some(now) = &mut self.now else {
                return;
            };
            match e {
                Event::Page(said) if said.n != now.number => {}
                Event::Page(said) => match said.is.as_str() {
                    "info" => {
                        let (title, artist) = names(&said.page);
                        let some = |s: String| Some(s).filter(|s| !s.trim().is_empty());
                        now.wish.link.push(Item::Info(TrackInfo {
                            title: some(said.title).or(title),
                            artist: some(said.artist).or(artist),
                            duration: Duration::try_from_secs_f64(said.duration).ok(),
                            codec: "Suno".into(),
                            rate: RATE,
                            channels: 2,
                            ..TrackInfo::default()
                        }));
                    }
                    "sound" if now.flow != Flow::Open && !now.held => now.turn(Flow::Coming),
                    "gap" if now.flow != Flow::Shut => now.turn(Flow::Closing),
                    "end" => {
                        now.over = true;
                        now.held = false;
                        now.turn(Flow::Closing);
                    }
                    "failed" => {
                        log::line(&format!("Suno: {}", said.why));
                        let lost = now.begun;
                        self.end(Err(if lost {
                            Problem::Lost
                        } else {
                            Problem::NotMusic
                        }));
                    }
                    _ => {}
                },
                Event::Leads(loading, address) => {
                    let ours = match &now.id {
                        Some(_) => address.contains(&format!("#lama={},", now.number)),
                        None => true,
                    };
                    if ours {
                        now.loading = Some(loading);
                    }
                    if now.id.is_none()
                        && let Some(Song::Id(id)) = song(&address)
                    {
                        let start = now.wish.start.as_secs_f64();
                        let address = embedded(&id, now.number, start);
                        now.id = Some(id);
                        now.loading = None;
                        self.go_to(&address);
                    }
                }
                // The end of a loading that something else has replaced.
                Event::Loaded(loading, _) if now.loading != Some(loading) => {}
                Event::Loaded(_, Ok(status)) if status < 400 => {
                    self.page = now.id.clone();
                    if self.page.is_none() {
                        // A short link Suno does not know leads to its front page.
                        self.end(Err(Problem::NotFound));
                    }
                }
                Event::Loaded(_, how) => {
                    log::line(&format!("Suno: page not loaded: {how:?}"));
                    self.end(Err(match how {
                        Ok(404 | 410) => Problem::NotFound,
                        Ok(401 | 403) => Problem::Refused,
                        _ => Problem::Unreachable,
                    }));
                }
            }
        }

        /// The sound of the browser into the store.
        fn pass_on(&mut self) {
            let Some(capture) = &self.capture else {
                return;
            };
            let packets: Vec<Vec<f32>> = capture.packets.try_iter().collect();
            if capture.failed.load(Ordering::Relaxed) {
                self.capture = None;
                return self.end(Err(Problem::NoPlayer));
            }
            let Some(now) = &mut self.now else {
                return;
            };
            for p in packets {
                if let Some(sound) = now.take(&p) {
                    now.begun = true;
                    let loud: Vec<f32> = sound.iter().map(|v| v / GAIN).collect();
                    let mut audio = Vec::new();
                    if let Err(e) = now.converter.convert(&loud, &mut audio) {
                        log::line(&format!("Suno: {e}"));
                    }
                    now.wish.link.push(Item::Audio(audio));
                }
            }
            if now.flow == Flow::Closing && now.since.elapsed() > TAIL {
                now.turn(Flow::Shut);
            }
        }
    }

    impl Drop for Now {
        fn drop(&mut self) {
            let dry = self.wish.link.ran_dry();
            if dry > 0 {
                log::line(&format!("Suno: the sound came too slowly {dry} times"));
            }
        }
    }

    impl Now {
        fn turn(&mut self, flow: Flow) {
            self.flow = flow;
            self.since = Instant::now();
        }

        /// The part of a packet (stereo) that belongs to the song.
        fn take<'a>(&mut self, p: &'a [f32]) -> Option<&'a [f32]> {
            match self.flow {
                Flow::Shut => None,
                Flow::Open => Some(p),
                Flow::Coming => {
                    let first = p.iter().position(|&v| v != 0.0);
                    if first.is_none() && self.since.elapsed() < SILENT_START {
                        return None;
                    }
                    self.turn(Flow::Open);
                    Some(&p[first.unwrap_or(0) / 2 * 2..])
                }
                Flow::Closing => {
                    let end = p
                        .iter()
                        .rposition(|&v| v != 0.0)
                        .map_or(0, |i| i / 2 * 2 + 2);
                    if end < p.len() {
                        self.turn(Flow::Shut);
                    }
                    (end > 0).then(|| &p[..end])
                }
            }
        }
    }

    fn embedded(id: &str, number: u64, start: f64) -> String {
        // The part after # stays in the browser: it is for suno.js.
        format!("https://suno.com/embed/{id}?autoplay=1#lama={number},{start:.3}")
    }

    /// Makes the browser's events land in `events`.
    unsafe fn listen(web: &ICoreWebView2, events: &Events) -> Result<()> {
        let mut token = 0;
        // SAFETY: COM calls on the browser's own thread.
        unsafe {
            let e = events.clone();
            web.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let said = text(|s| args.TryGetWebMessageAsString(s))?;
                    if let Ok(said) = serde_json::from_str(&said) {
                        e.borrow_mut().push_back(Event::Page(said));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = events.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let address = text(|s| args.Uri(s))?;
                    let ours = ["https://suno.com/", "https://www.suno.com/"];
                    if !ours.iter().any(|o| address.starts_with(o)) {
                        log::line("Suno: does not follow a link to another site");
                        return args.SetCancel(true);
                    }
                    let mut id = 0;
                    args.NavigationId(&mut id)?;
                    e.borrow_mut().push_back(Event::Leads(id, address));
                    Ok(())
                })),
                &mut token,
            )?;
            let e = events.clone();
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let (mut id, mut fine) = (0, windows::core::BOOL(0));
                    args.NavigationId(&mut id)?;
                    args.IsSuccess(&mut fine)?;
                    let mut status = 0;
                    let more: ICoreWebView2NavigationCompletedEventArgs2 = args.cast()?;
                    more.HttpStatusCode(&mut status)?;
                    let mut error = COREWEBVIEW2_WEB_ERROR_STATUS(0);
                    args.WebErrorStatus(&mut error)?;
                    // An error page of the site has a status, too.
                    let how = if fine.as_bool() || status >= 400 {
                        Ok(status)
                    } else {
                        Err(error.0)
                    };
                    e.borrow_mut().push_back(Event::Loaded(id, how));
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| match args {
                    Some(args) => args.SetHandled(true),
                    None => Ok(()),
                })),
                &mut token,
            )
        }
    }

    /// The sound of one process and its children, as it plays.
    struct Capture {
        /// Interleaved stereo at `RATE`.
        packets: Receiver<Vec<f32>>,
        failed: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    impl Capture {
        fn start(pid: u32) -> Result<Self> {
            let (tx, packets) = mpsc::channel();
            let (failed, stop) = <(Arc<AtomicBool>, Arc<AtomicBool>)>::default();
            let thread = {
                let (failed, stop) = (failed.clone(), stop.clone());
                thread::Builder::new()
                    .name("lama-suno-sound".into())
                    .spawn(move || {
                        // SAFETY: COM for this thread; see `capture`.
                        let done = unsafe {
                            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                            capture(pid, &tx, &stop)
                        };
                        if let Err(e) = done {
                            log::line(&format!("no sound from the browser: {e}"));
                            failed.store(true, Ordering::Relaxed);
                        }
                    })?
            };
            Ok(Self {
                packets,
                failed,
                stop,
                thread: Some(thread),
            })
        }
    }

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Activated(Sender<()>);

    impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
        fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }
    }

    /// SAFETY: needs COM on this thread.
    unsafe fn capture(pid: u32, packets: &Sender<Vec<f32>>, stop: &AtomicBool) -> Result<()> {
        let mut what = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        // SAFETY: the calls below follow Microsoft's "ApplicationLoopback"
        // sample. `what` outlives the activation, and dropping the variant
        // would free it, so the variant is never dropped. GetBuffer hands out
        // `frames` stereo float frames until ReleaseBuffer.
        unsafe {
            let mut variant = ManuallyDrop::new(PROPVARIANT::default());
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB {
                cbSize: size_of_val(&what) as u32,
                pBlobData: (&raw mut what).cast(),
            };
            let (tx, rx) = mpsc::channel();
            let done: IActivateAudioInterfaceCompletionHandler = Activated(tx).into();
            let activation = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*variant),
                &done,
            )?;
            let _ = rx.recv_timeout(Duration::from_secs(10));
            let (mut result, mut client) = (HRESULT(0), None);
            activation.GetActivateResult(&mut result, &mut client)?;
            result.ok()?;
            let nothing = windows::core::Error::from(windows::Win32::Foundation::E_POINTER);
            let client: IAudioClient = client.ok_or(nothing)?.cast()?;
            let format = WAVEFORMATEX {
                wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                200_000,
                0,
                &format,
                None,
            )?;
            let ready = CreateEventW(None, false, false, None)?;
            client.SetEventHandle(ready)?;
            let sound: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            while !stop.load(Ordering::Relaxed) {
                WaitForSingleObject(ready, 100);
                while sound.GetNextPacketSize()? > 0 {
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                    sound.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let samples = frames as usize * 2;
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    let packet = if silent {
                        vec![0.0; samples]
                    } else {
                        std::slice::from_raw_parts(data.cast::<f32>(), samples).to_vec()
                    };
                    sound.ReleaseBuffer(frames)?;
                    if packets.send(packet).is_err() {
                        break;
                    }
                }
            }
            client.Stop()?;
            windows::Win32::Foundation::CloseHandle(ready)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01234567-89ab-4cde-8f01-23456789abcd";

    #[test]
    fn links_to_songs() {
        let id = Some(Song::Id(ID.into()));
        assert_eq!(song(&format!("https://suno.com/song/{ID}")), id);
        assert_eq!(song(&format!("HTTPS://www.Suno.com/song/{ID}/?sh=x#a")), id);
        let upper = ID.to_uppercase();
        assert_eq!(song(&format!("https://suno.com/embed/{upper}")), id);
        assert_eq!(
            song("https://suno.com/s/aB3dE"),
            Some(Song::Short("aB3dE".into()))
        );
        for other in [
            "https://suno.com",
            "https://suno.com/song/",
            "https://suno.com/song/abc",
            "https://suno.com/playlist/01234567-89ab-4cde-8f01-23456789abcd",
            "https://suno.com.evil.pl/song/01234567-89ab-4cde-8f01-23456789abcd",
            "https://suno.com/s/a\"b",
            r"D:\suno.com\song\01234567-89ab-4cde-8f01-23456789abcd",
        ] {
            assert_eq!(song(other), None, "{other}");
        }
    }

    #[test]
    fn what_suno_writes_into_files() {
        let comment = format!("made with suno; created=2026-12-06T10:34:30Z; id={ID}");
        assert_eq!(id_in_comment(&comment).as_deref(), Some(ID));
        assert_eq!(id_in_comment("made with suno; id=1"), None);
        assert_eq!(id_in_comment(&format!("id={ID}")), None);
        assert_eq!(id_in_comment(""), None);
    }

    #[test]
    fn names_from_the_page() {
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(
            names("Stand by Me by Xan | Suno"),
            (some("Stand by Me"), some("Xan"))
        );
        assert_eq!(names("Suno"), (None, None));
        assert_eq!(names(""), (None, None));
    }
}
